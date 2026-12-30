import AVFoundation
import Foundation
import VersyxDeskLogic

/// Low-latency 48 kHz stereo remote audio player powered by `AVAudioEngine` + `AVAudioSourceNode`
/// and a lock-free C11 SPSC `AudioRingBuffer`.
///
/// Real-time audio thread guarantees:
/// - `MobileOpusDecoder` runs exclusively on a serial `.userInteractive` decode queue (never on
///   CoreAudio's RT render thread), synthesizing up to 3 PLC frames on Opus sequence gaps.
/// - `AVAudioSourceNode` render block reads directly from `AudioRingBuffer` with zero locks, zero
///   heap allocations, jitter pre-roll, and 5 ms fade-out on underrun.
/// - Observes `AVAudioSession` interruptions and route changes and deactivates cleanly on mute/stop.
final class MobileAudioPlayer: @unchecked Sendable {
    private static let maxPlcFramesPerGap: UInt32 = 3

    private let decodeQueue = DispatchQueue(label: "digital.versyx.audio.decode", qos: .userInteractive)
    private let ringBuffer: AudioRingBuffer
    private let opusDecoder: OpusDecoderDriverProtocol?

    private let engineLock = NSLock()
    private var audioEngine: AVAudioEngine?
    private var sourceNode: AVAudioSourceNode?
    private var isRunning: Bool = false
    private var isMuted: Bool = false
    private var pausedByInterruption: Bool = false
    private var lastOpusSeq: UInt32?
    private var interruptionObserver: NSObjectProtocol?
    private var routeChangeObserver: NSObjectProtocol?

    init(
        opusDecoder: OpusDecoderDriverProtocol?,
        ringBuffer: AudioRingBuffer = AudioRingBuffer()
    ) {
        self.opusDecoder = opusDecoder
        self.ringBuffer = ringBuffer
        installAudioSessionObservers()
    }

    deinit {
        removeAudioSessionObservers()
        stop()
    }

    func start() {
        engineLock.lock()
        guard !isRunning else {
            engineLock.unlock()
            return
        }
        isRunning = true
        pausedByInterruption = false
        let muted = isMuted
        if !muted {
            configureAudioSession(active: true)
            _ = startEngineLocked()
        }
        engineLock.unlock()
    }

    func stop() {
        engineLock.lock()
        let hadActiveEngine = (audioEngine != nil)
        let wasRunning = isRunning
        isRunning = false
        pausedByInterruption = false
        tearDownEngineLocked()
        engineLock.unlock()

        // Consumer CoreAudio render thread is now guaranteed stopped and `engineLock` is released,
        // so resetting producer state and the SPSC ring buffer synchronously is strictly race-free.
        decodeQueue.sync {
            self.lastOpusSeq = nil
            try? self.opusDecoder?.reset()
            self.ringBuffer.reset()
        }

        if wasRunning && hadActiveEngine {
            configureAudioSession(active: false)
        }
    }

    func setMuted(_ muted: Bool) {
        engineLock.lock()
        let changed = (isMuted != muted)
        isMuted = muted
        let hadActiveEngine = (audioEngine != nil)
        if changed && muted {
            tearDownEngineLocked()
        }
        let shouldStartNow = (changed && !muted && isRunning && !pausedByInterruption)
        engineLock.unlock()

        guard changed else { return }

        if muted {
            // Engine is torn down and lock released: drain/reset safely before returning.
            decodeQueue.sync {
                self.lastOpusSeq = nil
                try? self.opusDecoder?.reset()
                self.ringBuffer.reset()
            }
            if hadActiveEngine {
                configureAudioSession(active: false)
            }
        } else if shouldStartNow {
            engineLock.lock()
            if isRunning && !isMuted && !pausedByInterruption {
                configureAudioSession(active: true)
                _ = startEngineLocked()
            }
            engineLock.unlock()
        }
    }

    /// Feeds incoming Opus or 48 kHz stereo PCM audio packets from Rust off the main thread.
    func enqueue(_ packet: AudioPacketModel) {
        engineLock.lock()
        let muted = isMuted
        engineLock.unlock()
        guard !muted else { return }

        decodeQueue.async { [weak self] in
            self?.decodeOnQueue(packet)
        }
    }

    // MARK: - Serial Opus Decode & Ring Buffer Write

    private func decodeOnQueue(_ packet: AudioPacketModel) {
        switch packet {
        case .opus(let seq, let payload):
            guard let decoder = opusDecoder else { return }
            if let prev = lastOpusSeq {
                let delta = seq &- prev
                if delta == 0 || delta > 0x7FFF_FFFF {
                    // Duplicate or out-of-order late packet: drop quietly.
                    return
                }
                if delta > 1 && delta <= Self.maxPlcFramesPerGap + 1 {
                    let missing = delta - 1
                    for _ in 0..<missing {
                        if let plc = try? decoder.decodePlc() {
                            ringBuffer.write(plc)
                        }
                    }
                } else if delta > Self.maxPlcFramesPerGap + 1 {
                    try? decoder.reset()
                }
            }
            lastOpusSeq = seq
            if let pcm = try? decoder.decodeFrame(opusPayload: payload) {
                ringBuffer.write(pcm)
            }

        case .pcmStereo48k(_, let samples):
            ringBuffer.write(samples)
        }
    }

    // MARK: - AVAudioEngine & AVAudioSession Lifecycle

    private func configureAudioSession(active: Bool) {
        let session = AVAudioSession.sharedInstance()
        do {
            if active {
                try session.setCategory(.playback, mode: .default, options: [])
                try session.setPreferredSampleRate(Double(AudioRingBuffer.sampleRate))
                try session.setPreferredIOBufferDuration(0.005)
                try session.setActive(true)
            } else {
                try session.setActive(false, options: [.notifyOthersOnDeactivation])
            }
        } catch {
            // Non-fatal: Simulator or restricted audio route may reject preferred buffer duration.
        }
    }

    private func startEngineLocked() -> Bool {
        guard !isMuted else { return false }
        tearDownEngineLocked()

        guard let format = AVAudioFormat(
            commonFormat: .pcmFormatFloat32,
            sampleRate: Double(AudioRingBuffer.sampleRate),
            channels: AVAudioChannelCount(AudioRingBuffer.channels),
            interleaved: false
        ) else {
            return false
        }

        let engine = AVAudioEngine()
        let ring = self.ringBuffer
        let node = AVAudioSourceNode(format: format) { _, _, frameCount, audioBufferList -> OSStatus in
            let abl = UnsafeMutableAudioBufferListPointer(audioBufferList)
            let count = Int(frameCount)
            if abl.count >= 2,
               let leftPtr = abl[0].mData?.assumingMemoryBound(to: Float.self),
               let rightPtr = abl[1].mData?.assumingMemoryBound(to: Float.self) {
                _ = ring.readDeinterleaved(left: leftPtr, right: rightPtr, frameCount: count, gain: 1.0)
            } else {
                for buffer in abl {
                    if let data = buffer.mData {
                        memset(data, 0, Int(buffer.mDataByteSize))
                    }
                }
            }
            return noErr
        }

        engine.attach(node)
        engine.connect(node, to: engine.mainMixerNode, format: format)
        engine.prepare()
        do {
            try engine.start()
            self.audioEngine = engine
            self.sourceNode = node
            return true
        } catch {
            engine.stop()
            return false
        }
    }

    private func tearDownEngineLocked() {
        if let engine = audioEngine {
            engine.stop()
            if let node = sourceNode {
                engine.detach(node)
            }
        }
        sourceNode = nil
        audioEngine = nil
    }

    private func installAudioSessionObservers() {
        let center = NotificationCenter.default
        interruptionObserver = center.addObserver(
            forName: AVAudioSession.interruptionNotification,
            object: AVAudioSession.sharedInstance(),
            queue: nil
        ) { [weak self] notification in
            self?.handleInterruption(notification)
        }
        routeChangeObserver = center.addObserver(
            forName: AVAudioSession.routeChangeNotification,
            object: AVAudioSession.sharedInstance(),
            queue: nil
        ) { [weak self] notification in
            self?.handleRouteChange(notification)
        }
    }

    private func removeAudioSessionObservers() {
        let center = NotificationCenter.default
        if let obs = interruptionObserver { center.removeObserver(obs) }
        if let obs = routeChangeObserver { center.removeObserver(obs) }
        interruptionObserver = nil
        routeChangeObserver = nil
    }

    private func handleInterruption(_ notification: Notification) {
        guard let info = notification.userInfo,
              let rawType = info[AVAudioSessionInterruptionTypeKey] as? UInt,
              let type = AVAudioSession.InterruptionType(rawValue: rawType)
        else { return }

        engineLock.lock()
        defer { engineLock.unlock() }
        switch type {
        case .began:
            if isRunning {
                pausedByInterruption = true
                audioEngine?.pause()
            }
        case .ended:
            let rawOpts = (info[AVAudioSessionInterruptionOptionKey] as? UInt) ?? 0
            let opts = AVAudioSession.InterruptionOptions(rawValue: rawOpts)
            if pausedByInterruption && isRunning && !isMuted && opts.contains(.shouldResume) {
                pausedByInterruption = false
                configureAudioSession(active: true)
                _ = startEngineLocked()
            }
        @unknown default:
            break
        }
    }

    private func handleRouteChange(_ notification: Notification) {
        guard let info = notification.userInfo,
              let rawReason = info[AVAudioSessionRouteChangeReasonKey] as? UInt,
              let reason = AVAudioSession.RouteChangeReason(rawValue: rawReason)
        else { return }

        engineLock.lock()
        defer { engineLock.unlock() }
        guard isRunning && !isMuted && !pausedByInterruption else { return }

        switch reason {
        case .oldDeviceUnavailable, .newDeviceAvailable, .categoryChange:
            // Rebuild cleanly so hardware sample rate / channel route updates take effect without glitches.
            configureAudioSession(active: true)
            _ = startEngineLocked()
        default:
            break
        }
    }
}
