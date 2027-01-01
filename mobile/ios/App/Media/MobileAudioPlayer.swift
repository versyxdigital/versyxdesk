import AVFoundation
import Foundation
import VersyxDeskLogic

/// Low-latency 48 kHz stereo remote audio player powered by `AVAudioEngine` + `AVAudioSourceNode`
/// and a lock-free C11 SPSC `AudioRingBuffer`.
///
/// Real-time & lifecycle guarantees:
/// - `MobileOpusDecoder` runs exclusively on a serial `.userInteractive` decode queue (never on
///   CoreAudio's RT render thread), synthesizing up to 3 PLC frames on Opus sequence gaps.
/// - `enqueue(_:)` checks a lock-free atomic `mutedFlag` without ever touching lifecycle locks.
/// - All `AVAudioSession` & `AVAudioEngine` lifecycle operations run on a dedicated serial
///   `lifecycleQueue` off `@MainActor` so UI interactions never hitch on CoreAudio IPC.
/// - Observes interruptions, route changes (without recursive `.categoryChange` loops), engine
///   configuration changes, and media services resets.
final class MobileAudioPlayer: @unchecked Sendable {
    private static let maxPlcFramesPerGap: UInt32 = 3

    private let lifecycleQueue = DispatchQueue(label: "digital.versyx.audio.lifecycle", qos: .userInitiated)
    private let decodeQueue = DispatchQueue(label: "digital.versyx.audio.decode", qos: .userInteractive)
    private let ringBuffer: AudioRingBuffer
    private let opusDecoder: OpusDecoderDriverProtocol?
    private let mutedFlag = AtomicBoolFlag(false)
    private let stoppedFlag = AtomicBoolFlag(false)
    private let backgroundPausedFlag = AtomicBoolFlag(false)

    // Accessed strictly on `lifecycleQueue`.
    private var audioEngine: AVAudioEngine?
    private var sourceNode: AVAudioSourceNode?
    private var isRunning: Bool = false
    private var isMuted: Bool = false
    private var pausedByInterruption: Bool = false

    // Accessed strictly on `decodeQueue`.
    private var lastOpusSeq: UInt32?

    private var interruptionObserver: NSObjectProtocol?
    private var routeChangeObserver: NSObjectProtocol?
    private var configChangeObserver: NSObjectProtocol?
    private var mediaResetObserver: NSObjectProtocol?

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
        stopSyncForDeinit()
    }

    func start() {
        stoppedFlag.value = false
        backgroundPausedFlag.value = false
        lifecycleQueue.async { [weak self] in
            guard let self, !self.isRunning, !self.stoppedFlag.value else { return }
            self.isRunning = true
            self.pausedByInterruption = false
            if !self.isMuted && !self.backgroundPausedFlag.value {
                self.configureAudioSession(active: true)
                _ = self.startEngineOnLifecycleQueue()
            }
        }
    }

    func stop() {
        stoppedFlag.value = true
        backgroundPausedFlag.value = false
        // Capture `self` strongly for async teardown so `disconnect()` releasing the last
        // reference performs `AVAudioSession.setActive(false)` off `@MainActor` instead of
        // synchronously inside `deinit`.
        lifecycleQueue.async {
            let hadActiveEngine = (self.audioEngine != nil)
            let wasRunning = self.isRunning
            self.isRunning = false
            self.pausedByInterruption = false
            self.tearDownEngineOnLifecycleQueue()
            self.resetDecoderAndRingBufferSync()
            if wasRunning && hadActiveEngine {
                self.configureAudioSession(active: false)
            }
        }
    }

    /// Suspends audio engine playback and deactivates `AVAudioSession` when the app moves out of
    /// foreground so silent audio never drains battery or runs in the background.
    func pauseForBackground() {
        backgroundPausedFlag.value = true
        lifecycleQueue.async { [weak self] in
            guard let self, self.backgroundPausedFlag.value else { return }
            let hadActiveEngine = (self.audioEngine != nil)
            self.tearDownEngineOnLifecycleQueue()
            self.resetDecoderAndRingBufferSync()
            if hadActiveEngine {
                self.configureAudioSession(active: false)
            }
        }
    }

    /// Waits for queued `lifecycleQueue` transitions to complete (for deterministic XCTest assertions).
    func flushPendingLifecycleForTesting() {
        lifecycleQueue.sync {}
    }

    /// Re-engages playback when returning to the foreground if backgrounded, if an earlier
    /// interruption ended without `.shouldResume`, or if media services restarted.
    func resumeIfNeeded() {
        backgroundPausedFlag.value = false
        lifecycleQueue.async { [weak self] in
            guard let self,
                  self.isRunning,
                  !self.isMuted,
                  !self.stoppedFlag.value,
                  !self.backgroundPausedFlag.value
            else { return }
            self.pausedByInterruption = false
            if self.audioEngine?.isRunning != true {
                self.tearDownEngineOnLifecycleQueue()
                self.resetDecoderAndRingBufferSync()
                self.configureAudioSession(active: true)
                _ = self.startEngineOnLifecycleQueue()
            }
        }
    }

    func setMuted(_ muted: Bool) {
        mutedFlag.value = muted
        lifecycleQueue.async { [weak self] in
            guard let self else { return }
            // Coalesce rapid mute -> unmute toggles: read the latest desired atomic state so a
            // stale mute block never tears down or wipes packets decoded after a newer unmute.
            let desiredMuted = self.mutedFlag.value
            let changed = (self.isMuted != desiredMuted)
            self.isMuted = desiredMuted
            guard changed else { return }

            if desiredMuted {
                let hadActiveEngine = (self.audioEngine != nil)
                self.tearDownEngineOnLifecycleQueue()
                self.resetDecoderAndRingBufferSync()
                if hadActiveEngine {
                    self.configureAudioSession(active: false)
                }
            } else if self.isRunning && !self.stoppedFlag.value && !self.backgroundPausedFlag.value {
                self.pausedByInterruption = false
                self.configureAudioSession(active: true)
                _ = self.startEngineOnLifecycleQueue()
            }
        }
    }

    /// Feeds incoming Opus or 48 kHz stereo PCM audio packets from Rust off the main thread.
    func enqueue(_ packet: AudioPacketModel) {
        guard !mutedFlag.value && !stoppedFlag.value && !backgroundPausedFlag.value else { return }
        decodeQueue.async { [weak self] in
            guard let self, !self.mutedFlag.value && !self.stoppedFlag.value && !self.backgroundPausedFlag.value else { return }
            self.decodeOnQueue(packet)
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

    /// Safe to invoke strictly while `audioEngine` is stopped/paused on `lifecycleQueue`.
    private func resetDecoderAndRingBufferSync() {
        decodeQueue.sync {
            self.lastOpusSeq = nil
            try? self.opusDecoder?.reset()
            self.ringBuffer.reset()
        }
    }

    private func stopSyncForDeinit() {
        stoppedFlag.value = true
        let engine = audioEngine
        let node = sourceNode
        audioEngine = nil
        sourceNode = nil
        if let engine {
            engine.stop()
            if let node { engine.detach(node) }
            try? AVAudioSession.sharedInstance().setActive(false, options: [.notifyOthersOnDeactivation])
        }
    }

    // MARK: - AVAudioEngine & AVAudioSession Lifecycle (Runs on `lifecycleQueue`)

    private func configureAudioSession(active: Bool) {
        let session = AVAudioSession.sharedInstance()
        if active {
            // Isolate preferred sample-rate / IO-buffer hints so Simulator or restricted Bluetooth
            // routes never prevent `setActive(true)` from executing.
            try? session.setCategory(.playback, mode: .default, options: [])
            try? session.setPreferredSampleRate(Double(AudioRingBuffer.sampleRate))
            try? session.setPreferredIOBufferDuration(0.005)
            try? session.setActive(true)
        } else {
            try? session.setActive(false, options: [.notifyOthersOnDeactivation])
        }
    }

    private func startEngineOnLifecycleQueue() -> Bool {
        guard !isMuted else { return false }
        tearDownEngineOnLifecycleQueue()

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
            installConfigChangeObserver(for: engine)
            return true
        } catch {
            engine.stop()
            return false
        }
    }

    private func tearDownEngineOnLifecycleQueue() {
        if let obs = configChangeObserver {
            NotificationCenter.default.removeObserver(obs)
            configChangeObserver = nil
        }
        if let engine = audioEngine {
            engine.stop()
            if let node = sourceNode {
                engine.detach(node)
            }
        }
        sourceNode = nil
        audioEngine = nil
    }

    private func installConfigChangeObserver(for engine: AVAudioEngine) {
        if let obs = configChangeObserver {
            NotificationCenter.default.removeObserver(obs)
        }
        let engineId = ObjectIdentifier(engine)
        configChangeObserver = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange,
            object: engine,
            queue: nil
        ) { [weak self] _ in
            self?.lifecycleQueue.async { [weak self] in
                guard let self,
                      let activeEngine = self.audioEngine,
                      ObjectIdentifier(activeEngine) == engineId,
                      !activeEngine.isRunning,
                      self.isRunning,
                      !self.isMuted,
                      !self.pausedByInterruption,
                      !self.backgroundPausedFlag.value,
                      !self.stoppedFlag.value
                else { return }
                self.tearDownEngineOnLifecycleQueue()
                self.resetDecoderAndRingBufferSync()
                self.configureAudioSession(active: true)
                _ = self.startEngineOnLifecycleQueue()
            }
        }
    }

    private func installAudioSessionObservers() {
        let center = NotificationCenter.default
        let session = AVAudioSession.sharedInstance()
        interruptionObserver = center.addObserver(
            forName: AVAudioSession.interruptionNotification,
            object: session,
            queue: nil
        ) { [weak self] notification in
            let rawType = notification.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt
            let rawOpts = (notification.userInfo?[AVAudioSessionInterruptionOptionKey] as? UInt) ?? 0
            self?.lifecycleQueue.async { [weak self] in
                self?.handleInterruption(rawType: rawType, rawOpts: rawOpts)
            }
        }
        routeChangeObserver = center.addObserver(
            forName: AVAudioSession.routeChangeNotification,
            object: session,
            queue: nil
        ) { [weak self] notification in
            let rawReason = notification.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt
            self?.lifecycleQueue.async { [weak self] in
                self?.handleRouteChange(rawReason: rawReason)
            }
        }
        mediaResetObserver = center.addObserver(
            forName: AVAudioSession.mediaServicesWereResetNotification,
            object: session,
            queue: nil
        ) { [weak self] _ in
            self?.lifecycleQueue.async { [weak self] in
                guard let self else { return }
                self.tearDownEngineOnLifecycleQueue()
                self.resetDecoderAndRingBufferSync()
                if self.isRunning && !self.isMuted && !self.pausedByInterruption && !self.backgroundPausedFlag.value && !self.stoppedFlag.value {
                    self.configureAudioSession(active: true)
                    _ = self.startEngineOnLifecycleQueue()
                }
            }
        }
    }

    private func removeAudioSessionObservers() {
        let center = NotificationCenter.default
        if let obs = interruptionObserver { center.removeObserver(obs) }
        if let obs = routeChangeObserver { center.removeObserver(obs) }
        if let obs = configChangeObserver { center.removeObserver(obs) }
        if let obs = mediaResetObserver { center.removeObserver(obs) }
        interruptionObserver = nil
        routeChangeObserver = nil
        configChangeObserver = nil
        mediaResetObserver = nil
    }

    private func handleInterruption(rawType: UInt?, rawOpts: UInt) {
        guard let rawType, let type = AVAudioSession.InterruptionType(rawValue: rawType) else { return }
        switch type {
        case .began:
            if isRunning {
                pausedByInterruption = true
                audioEngine?.pause()
                resetDecoderAndRingBufferSync()
            }
        case .ended:
            let wasPaused = pausedByInterruption
            // Always clear `pausedByInterruption` on `.ended` so audio never gets stuck muted
            // when iOS omits `.shouldResume` (e.g. after Siri or a transient notification).
            pausedByInterruption = false
            let opts = AVAudioSession.InterruptionOptions(rawValue: rawOpts)
            if wasPaused && isRunning && !isMuted && !backgroundPausedFlag.value && !stoppedFlag.value && opts.contains(.shouldResume) {
                resetDecoderAndRingBufferSync()
                configureAudioSession(active: true)
                _ = startEngineOnLifecycleQueue()
            }
        @unknown default:
            break
        }
    }

    private func handleRouteChange(rawReason: UInt?) {
        guard let rawReason, let reason = AVAudioSession.RouteChangeReason(rawValue: rawReason) else { return }
        guard isRunning && !isMuted && !pausedByInterruption && !backgroundPausedFlag.value && !stoppedFlag.value else { return }

        switch reason {
        case .oldDeviceUnavailable, .newDeviceAvailable:
            // Rebuild cleanly when Bluetooth / wired audio output connects or disconnects.
            // Stop the active AVAudioEngine BEFORE resetting the SPSC ring buffer so CoreAudio's
            // RT render thread is guaranteed idle. Never call `setCategory` on `.categoryChange`.
            tearDownEngineOnLifecycleQueue()
            resetDecoderAndRingBufferSync()
            configureAudioSession(active: true)
            _ = startEngineOnLifecycleQueue()
        default:
            break
        }
    }
}
