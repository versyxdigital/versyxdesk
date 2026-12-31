#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <jni.h>
#include <memory>
#include <mutex>
#include <vector>

#include <android/log.h>
#include <oboe/Oboe.h>

namespace {

constexpr const char* kLogTag = "VersyxOboe";
constexpr int32_t kSampleRate = 48000;
constexpr int32_t kChannelCount = 2;
// Power-of-two capacity: 32,768 interleaved stereo floats (~341 ms @ 48 kHz stereo).
constexpr size_t kRingCapacitySamples = 32768;
constexpr size_t kRingMask = kRingCapacitySamples - 1;
// Maximum queued latency target before producer requests smooth latency trim (~140 ms).
constexpr size_t kMaxTargetQueuedSamples = 13440; // 140 ms * 48 * 2
// Smooth trim target keeping newest ~35 ms buffered so jitter spikes never create silent gaps.
constexpr size_t kTargetKeepSamples = 3360; // 35 ms * 48 * 2 (stereo aligned)

class LockFreePcmRingBuffer {
public:
    LockFreePcmRingBuffer() : buffer_(kRingCapacitySamples, 0.0f) {}

    size_t availableToRead() const {
        const uint64_t r = readIndex_.load(std::memory_order_acquire);
        const uint64_t w = writeIndex_.load(std::memory_order_acquire);
        return w >= r ? static_cast<size_t>(w - r) : 0;
    }

    size_t write(const float* src, size_t sampleCount) {
        if (src == nullptr || sampleCount == 0) {
            return 0;
        }
        // Align to stereo frame boundary.
        sampleCount &= ~static_cast<size_t>(1);
        const uint64_t r = readIndex_.load(std::memory_order_acquire);
        const uint64_t w = writeIndex_.load(std::memory_order_relaxed);
        const size_t queued = w >= r ? static_cast<size_t>(w - r) : 0;
        const size_t freeSpace = (kRingCapacitySamples - 2) > queued
            ? (kRingCapacitySamples - 2) - queued
            : 0;
        const size_t toWrite = std::min(sampleCount, freeSpace);
        if (toWrite == 0) {
            return 0;
        }

        const size_t start = static_cast<size_t>(w & kRingMask);
        const size_t firstChunk = std::min(toWrite, kRingCapacitySamples - start);
        std::memcpy(&buffer_[start], src, firstChunk * sizeof(float));
        if (toWrite > firstChunk) {
            std::memcpy(&buffer_[0], src + firstChunk, (toWrite - firstChunk) * sizeof(float));
        }

        writeIndex_.store(w + static_cast<uint64_t>(toWrite), std::memory_order_release);
        return toWrite;
    }

    size_t read(float* dst, size_t sampleCount, float gain) {
        if (dst == nullptr || sampleCount == 0) {
            return 0;
        }
        const uint64_t r = readIndex_.load(std::memory_order_relaxed);
        const uint64_t w = writeIndex_.load(std::memory_order_acquire);
        const size_t avail = w >= r ? static_cast<size_t>(w - r) : 0;
        const size_t toRead = std::min(sampleCount, avail);

        if (toRead > 0) {
            const size_t start = static_cast<size_t>(r & kRingMask);
            const size_t firstChunk = std::min(toRead, kRingCapacitySamples - start);
            for (size_t i = 0; i < firstChunk; ++i) {
                dst[i] = std::clamp(buffer_[start + i] * gain, -1.0f, 1.0f);
            }
            const size_t secondChunk = toRead - firstChunk;
            for (size_t i = 0; i < secondChunk; ++i) {
                dst[firstChunk + i] = std::clamp(buffer_[i] * gain, -1.0f, 1.0f);
            }
            readIndex_.store(r + static_cast<uint64_t>(toRead), std::memory_order_release);
        }

        if (toRead < sampleCount) {
            std::memset(dst + toRead, 0, (sampleCount - toRead) * sizeof(float));
        }
        return toRead;
    }

    void requestFlush() {
        flushRequested_.store(true, std::memory_order_release);
    }

    void requestLatencyTrim() {
        trimRequested_.store(true, std::memory_order_release);
    }

    void applyMaintenanceOnConsumer() {
        if (flushRequested_.exchange(false, std::memory_order_acq_rel)) {
            trimRequested_.store(false, std::memory_order_relaxed);
            const uint64_t w = writeIndex_.load(std::memory_order_acquire);
            readIndex_.store(w, std::memory_order_release);
            return;
        }
        if (trimRequested_.exchange(false, std::memory_order_acq_rel)) {
            const uint64_t r = readIndex_.load(std::memory_order_relaxed);
            const uint64_t w = writeIndex_.load(std::memory_order_acquire);
            const uint64_t avail = w >= r ? (w - r) : 0;
            if (avail > kTargetKeepSamples) {
                const uint64_t drop = (avail - kTargetKeepSamples) & ~static_cast<uint64_t>(1);
                readIndex_.store(r + drop, std::memory_order_release);
            }
        }
    }

    void resetUnlocked() {
        flushRequested_.store(false, std::memory_order_relaxed);
        trimRequested_.store(false, std::memory_order_relaxed);
        readIndex_.store(0, std::memory_order_relaxed);
        writeIndex_.store(0, std::memory_order_relaxed);
    }

private:
    std::vector<float> buffer_;
    alignas(64) std::atomic<uint64_t> readIndex_{0};
    alignas(64) std::atomic<uint64_t> writeIndex_{0};
    std::atomic<bool> flushRequested_{false};
    std::atomic<bool> trimRequested_{false};
};

class OboeAudioEngine final : public std::enable_shared_from_this<OboeAudioEngine>,
                              public oboe::AudioStreamDataCallback,
                              public oboe::AudioStreamErrorCallback {
public:
    OboeAudioEngine() = default;

    ~OboeAudioEngine() override {
        stop();
    }

    bool start() {
        std::lock_guard<std::mutex> lock(streamMutex_);
        shouldRun_.store(true, std::memory_order_release);
        return openAndStartLocked();
    }

    void stop() {
        shouldRun_.store(false, std::memory_order_release);
        std::lock_guard<std::mutex> lock(streamMutex_);
        closeStreamLocked();
        ring_.resetUnlocked();
    }

    int32_t writePcm(const float* samples, size_t sampleCount) {
        if (samples == nullptr || sampleCount == 0) {
            return 0;
        }
        if (ring_.availableToRead() > kMaxTargetQueuedSamples) {
            ring_.requestLatencyTrim();
        }
        return static_cast<int32_t>(ring_.write(samples, sampleCount));
    }

    void setGain(float gain) {
        gain_.store(std::clamp(gain, 0.0f, 1.0f), std::memory_order_relaxed);
    }

    void flush() {
        ring_.requestFlush();
    }

    int32_t queuedFrames() const {
        return static_cast<int32_t>(ring_.availableToRead() / kChannelCount);
    }

    int64_t underrunCount() const {
        return underruns_.load(std::memory_order_relaxed);
    }

    oboe::DataCallbackResult onAudioReady(
        oboe::AudioStream* /*audioStream*/,
        void* audioData,
        int32_t numFrames
    ) override {
        if (numFrames <= 0 || audioData == nullptr) {
            return oboe::DataCallbackResult::Continue;
        }
        ring_.applyMaintenanceOnConsumer();
        auto* out = static_cast<float*>(audioData);
        const size_t neededSamples = static_cast<size_t>(numFrames) * kChannelCount;
        const float gain = gain_.load(std::memory_order_relaxed);
        const size_t readSamples = ring_.read(out, neededSamples, gain);
        if (readSamples < neededSamples) {
            underruns_.fetch_add(1, std::memory_order_relaxed);
        }
        return oboe::DataCallbackResult::Continue;
    }

    void onErrorAfterClose(oboe::AudioStream* /*audioStream*/, oboe::Result error) override {
        __android_log_print(
            ANDROID_LOG_WARN,
            kLogTag,
            "Oboe stream closed with error %s; attempting automatic restart",
            oboe::convertToText(error)
        );
        if (!shouldRun_.load(std::memory_order_acquire)) {
            return;
        }
        std::lock_guard<std::mutex> lock(streamMutex_);
        stream_.reset();
        if (shouldRun_.load(std::memory_order_acquire)) {
            openAndStartLocked();
        }
    }

private:
    bool openAndStartLocked() {
        if (stream_ != nullptr && stream_->getState() == oboe::StreamState::Started) {
            return true;
        }
        closeStreamLocked();

        // Register shared_ptr callbacks so Oboe's error-callback thread safely retains
        // ownership even if Java calls nativeDestroy() concurrently with a route change.
        std::shared_ptr<OboeAudioEngine> self = shared_from_this();

        oboe::AudioStreamBuilder builder;
        builder.setDirection(oboe::Direction::Output)
            ->setPerformanceMode(oboe::PerformanceMode::LowLatency)
            ->setSharingMode(oboe::SharingMode::Exclusive)
            ->setFormat(oboe::AudioFormat::Float)
            ->setChannelCount(oboe::ChannelCount::Stereo)
            ->setSampleRate(kSampleRate)
            ->setUsage(oboe::Usage::Media)
            ->setContentType(oboe::ContentType::Music)
            ->setDataCallback(self)
            ->setErrorCallback(self);

        oboe::Result result = builder.openStream(stream_);
        if (result != oboe::Result::OK) {
            builder.setSharingMode(oboe::SharingMode::Shared);
            result = builder.openStream(stream_);
            if (result != oboe::Result::OK) {
                __android_log_print(
                    ANDROID_LOG_ERROR,
                    kLogTag,
                    "Failed to open Oboe stream: %s",
                    oboe::convertToText(result)
                );
                stream_.reset();
                return false;
            }
        }

        const int32_t framesPerBurst = stream_->getFramesPerBurst();
        if (framesPerBurst > 0) {
            stream_->setBufferSizeInFrames(framesPerBurst * 2);
        }

        result = stream_->requestStart();
        if (result != oboe::Result::OK) {
            __android_log_print(
                ANDROID_LOG_ERROR,
                kLogTag,
                "Failed to start Oboe stream: %s",
                oboe::convertToText(result)
            );
            closeStreamLocked();
            return false;
        }
        return true;
    }

    void closeStreamLocked() {
        if (stream_ != nullptr) {
            stream_->requestStop();
            stream_->close();
            stream_.reset();
        }
    }

    std::mutex streamMutex_;
    std::shared_ptr<oboe::AudioStream> stream_;
    LockFreePcmRingBuffer ring_;
    std::atomic<float> gain_{1.0f};
    std::atomic<int64_t> underruns_{0};
    std::atomic<bool> shouldRun_{false};
};

using EngineHolder = std::shared_ptr<OboeAudioEngine>;

EngineHolder* holderFromHandle(jlong handle) {
    return reinterpret_cast<EngineHolder*>(handle);
}

} // namespace

extern "C" {

JNIEXPORT jlong JNICALL
Java_digital_versyx_versyxdesk_audio_OboeNativeBridge_nativeCreate(JNIEnv*, jobject) {
    auto* holder = new EngineHolder(std::make_shared<OboeAudioEngine>());
    return reinterpret_cast<jlong>(holder);
}

JNIEXPORT jboolean JNICALL
Java_digital_versyx_versyxdesk_audio_OboeNativeBridge_nativeStart(JNIEnv*, jobject, jlong handle) {
    auto* holder = holderFromHandle(handle);
    if (holder == nullptr || !(*holder)) {
        return JNI_FALSE;
    }
    return (*holder)->start() ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT void JNICALL
Java_digital_versyx_versyxdesk_audio_OboeNativeBridge_nativeStop(JNIEnv*, jobject, jlong handle) {
    auto* holder = holderFromHandle(handle);
    if (holder != nullptr && *holder) {
        (*holder)->stop();
    }
}

JNIEXPORT void JNICALL
Java_digital_versyx_versyxdesk_audio_OboeNativeBridge_nativeDestroy(JNIEnv*, jobject, jlong handle) {
    auto* holder = holderFromHandle(handle);
    if (holder != nullptr) {
        if (*holder) {
            (*holder)->stop();
        }
        delete holder;
    }
}

JNIEXPORT jint JNICALL
Java_digital_versyx_versyxdesk_audio_OboeNativeBridge_nativeWritePcm(
    JNIEnv* env,
    jobject,
    jlong handle,
    jfloatArray pcmArray,
    jint sampleCount
) {
    auto* holder = holderFromHandle(handle);
    if (holder == nullptr || !(*holder) || pcmArray == nullptr || sampleCount <= 0) {
        return 0;
    }
    const jsize arrayLen = env->GetArrayLength(pcmArray);
    const size_t count = static_cast<size_t>(std::min<jint>(sampleCount, arrayLen));
    jfloat* elems = env->GetFloatArrayElements(pcmArray, nullptr);
    if (elems == nullptr) {
        return 0;
    }
    const int32_t written = (*holder)->writePcm(elems, count);
    env->ReleaseFloatArrayElements(pcmArray, elems, JNI_ABORT);
    return written;
}

JNIEXPORT void JNICALL
Java_digital_versyx_versyxdesk_audio_OboeNativeBridge_nativeSetGain(
    JNIEnv*,
    jobject,
    jlong handle,
    jfloat gain
) {
    auto* holder = holderFromHandle(handle);
    if (holder != nullptr && *holder) {
        (*holder)->setGain(gain);
    }
}

JNIEXPORT void JNICALL
Java_digital_versyx_versyxdesk_audio_OboeNativeBridge_nativeFlush(JNIEnv*, jobject, jlong handle) {
    auto* holder = holderFromHandle(handle);
    if (holder != nullptr && *holder) {
        (*holder)->flush();
    }
}

JNIEXPORT jint JNICALL
Java_digital_versyx_versyxdesk_audio_OboeNativeBridge_nativeGetQueuedFrames(
    JNIEnv*,
    jobject,
    jlong handle
) {
    auto* holder = holderFromHandle(handle);
    return (holder != nullptr && *holder) ? (*holder)->queuedFrames() : 0;
}

JNIEXPORT jlong JNICALL
Java_digital_versyx_versyxdesk_audio_OboeNativeBridge_nativeGetUnderrunCount(
    JNIEnv*,
    jobject,
    jlong handle
) {
    auto* holder = holderFromHandle(handle);
    return (holder != nullptr && *holder) ? (*holder)->underrunCount() : 0;
}

} // extern "C"
