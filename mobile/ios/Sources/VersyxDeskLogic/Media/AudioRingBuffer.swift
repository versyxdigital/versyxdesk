import Foundation
import VersyxAtomics

/// Lock-free, wait-free single-producer / single-consumer (SPSC) interleaved stereo `Float` ring
/// buffer backed by C11 acquire/release atomics (`VersyxAtomics`).
///
/// Safe for CoreAudio's real-time `AVAudioSourceNode` render thread:
/// - Zero mutexes, zero heap allocations on read/write, zero priority inversion.
/// - Power-of-two capacity (`65,536` floats = ~682 ms at 48 kHz stereo).
/// - Built-in jitter pre-roll (default 40 ms = 2 Opus frames) and smooth 5 ms underrun fade-out.
public final class AudioRingBuffer: @unchecked Sendable {
    public static let sampleRate: Int = 48_000
    public static let channels: Int = 2
    public static let opusFrameSamples: Int = 1_920 // 20 ms * 48 kHz * 2 channels
    public static let defaultCapacitySamples: Int = 65_536
    public static let defaultPrerollSamples: Int = opusFrameSamples * 2 // 40 ms

    public let capacity: Int
    private let mask: UInt64
    private let storage: UnsafeMutablePointer<Float>
    private let writeIndexPtr: UnsafeMutablePointer<VersyxAtomicU64>
    private let readIndexPtr: UnsafeMutablePointer<VersyxAtomicU64>
    private let prerollThreshold: Int
    private var primed: Bool = false
    private var lastLeftSample: Float = 0
    private var lastRightSample: Float = 0

    /// Creates a lock-free SPSC buffer with capacity rounded up to a power of two (minimum 4,096).
    public init(capacitySamples: Int = defaultCapacitySamples, prerollSamples: Int = defaultPrerollSamples) {
        var cap = 4096
        while cap < capacitySamples {
            cap <<= 1
        }
        self.capacity = cap
        self.mask = UInt64(cap - 1)
        self.prerollThreshold = max(0, min(prerollSamples, cap / 2))
        self.storage = .allocate(capacity: cap)
        self.storage.initialize(repeating: 0, count: cap)
        self.writeIndexPtr = .allocate(capacity: 1)
        self.writeIndexPtr.initialize(to: VersyxAtomicU64())
        self.readIndexPtr = .allocate(capacity: 1)
        self.readIndexPtr.initialize(to: VersyxAtomicU64())
        versyx_atomic_u64_init(self.writeIndexPtr, 0)
        versyx_atomic_u64_init(self.readIndexPtr, 0)
    }

    deinit {
        storage.deinitialize(count: capacity)
        storage.deallocate()
        writeIndexPtr.deinitialize(count: 1)
        writeIndexPtr.deallocate()
        readIndexPtr.deinitialize(count: 1)
        readIndexPtr.deallocate()
    }

    public var availableToRead: Int {
        let w = versyx_atomic_u64_load_acquire(writeIndexPtr)
        let r = versyx_atomic_u64_load_acquire(readIndexPtr)
        return Int(w &- r)
    }

    public var availableToWrite: Int {
        max(0, capacity - availableToRead)
    }

    /// Producer-thread write (interleaved stereo `Float` samples).
    /// Drops incoming overflow cleanly if consumer stalls so latency stays bounded.
    @discardableResult
    public func write(_ samples: [Float]) -> Int {
        guard !samples.isEmpty else { return 0 }
        return samples.withUnsafeBufferPointer { buf in
            guard let base = buf.baseAddress else { return 0 }
            return write(base, count: buf.count)
        }
    }

    @discardableResult
    public func write(_ src: UnsafePointer<Float>, count: Int) -> Int {
        guard count > 0 else { return 0 }
        let w = versyx_atomic_u64_load_relaxed(writeIndexPtr)
        let r = versyx_atomic_u64_load_acquire(readIndexPtr)
        let used = Int(w &- r)
        let freeSpace = max(0, capacity - used)
        let toWrite = min(count, freeSpace)
        guard toWrite > 0 else { return 0 }

        let startOffset = Int(w & mask)
        let firstPart = min(toWrite, capacity - startOffset)
        storage.advanced(by: startOffset).update(from: src, count: firstPart)
        let remaining = toWrite - firstPart
        if remaining > 0 {
            storage.update(from: src.advanced(by: firstPart), count: remaining)
        }

        versyx_atomic_u64_store_release(writeIndexPtr, w &+ UInt64(toWrite))
        return toWrite
    }

    /// Consumer-thread (CoreAudio RT) read into non-interleaved L / R buffers.
    /// Returns the number of stereo frames pulled from buffered audio (remaining frames are
    /// smoothly faded to silence to avoid audible pops on network underrun).
    @discardableResult
    public func readDeinterleaved(
        left: UnsafeMutablePointer<Float>,
        right: UnsafeMutablePointer<Float>,
        frameCount: Int,
        gain: Float = 1.0
    ) -> Int {
        guard frameCount > 0 else { return 0 }
        let r = versyx_atomic_u64_load_relaxed(readIndexPtr)
        let w = versyx_atomic_u64_load_acquire(writeIndexPtr)
        let availSamples = Int(w &- r)

        if !primed {
            if availSamples < prerollThreshold {
                for i in 0..<frameCount {
                    left[i] = 0
                    right[i] = 0
                }
                return 0
            }
            primed = true
        }

        let availFrames = availSamples / 2
        let framesToRead = min(frameCount, availFrames)

        var idx = r
        for i in 0..<framesToRead {
            let lPos = Int(idx & mask)
            let rPos = Int((idx &+ 1) & mask)
            let lVal = storage[lPos] * gain
            let rVal = storage[rPos] * gain
            left[i] = lVal
            right[i] = rVal
            lastLeftSample = lVal
            lastRightSample = rVal
            idx &+= 2
        }

        if framesToRead > 0 {
            versyx_atomic_u64_store_release(readIndexPtr, idx)
        }

        if framesToRead < frameCount {
            // Smooth linear fade-out over up to 240 frames (5 ms @ 48 kHz) on underrun.
            let missing = frameCount - framesToRead
            let fadeFrames = min(missing, 240)
            for j in 0..<missing {
                if j < fadeFrames {
                    let scale = Float(fadeFrames - 1 - j) / Float(max(1, fadeFrames))
                    left[framesToRead + j] = lastLeftSample * scale
                    right[framesToRead + j] = lastRightSample * scale
                } else {
                    left[framesToRead + j] = 0
                    right[framesToRead + j] = 0
                }
            }
            lastLeftSample = 0
            lastRightSample = 0
            primed = false
        }

        return framesToRead
    }

    /// Resets indices cleanly when audio stream is paused, muted, or reconnected.
    /// Must only be called when consumer audio engine is stopped or paused.
    public func reset() {
        versyx_atomic_u64_store_release(readIndexPtr, 0)
        versyx_atomic_u64_store_release(writeIndexPtr, 0)
        primed = false
        lastLeftSample = 0
        lastRightSample = 0
    }
}
