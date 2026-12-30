import Foundation
import VersyxDeskLogic

/// Adapts UniFFI `MobileSessionObserver` callbacks off Rust Tokio worker threads directly into
/// `DesktopSessionObserverProtocol` without hopping media frames onto `@MainActor`.
private final class UniFfiObserverAdapter: MobileSessionObserver, @unchecked Sendable {
    private weak var target: DesktopSessionObserverProtocol?

    init(target: DesktopSessionObserverProtocol) {
        self.target = target
    }

    func onStateChanged(state: MobileSessionState) {
        let mapped: SessionStateModel
        switch state {
        case .connecting:
            mapped = .connecting
        case .approvalPending(let timeoutSecs):
            mapped = .approvalPending(timeoutSecs: timeoutSecs)
        case .connected:
            mapped = .connected
        case .reconnecting(let attempt, let maxAttempts, let delayMs, let reason):
            mapped = .reconnecting(attempt: attempt, maxAttempts: maxAttempts, delayMs: delayMs, reason: reason)
        case .disconnected(let reason, let recoverable):
            mapped = .disconnected(reason: reason, recoverable: recoverable)
        }
        target?.onStateChanged(mapped)
    }

    func onReady(caps: MobileSessionCapabilities) {
        let activeTransport: ActiveTransportModel
        switch caps.activeTransport {
        case .tcp: activeTransport = .tcp
        case .quic: activeTransport = .quic
        case .sshTcp: activeTransport = .sshTcp
        }
        let mapped = SessionCapabilitiesModel(
            protocol: UniFfiCoreBridge.mapProtocol(caps.`protocol`),
            width: caps.width,
            height: caps.height,
            hostName: caps.hostName,
            hostVersion: caps.hostVersion,
            monitors: caps.monitors.map {
                MonitorInfoModel(
                    index: $0.index,
                    name: $0.name,
                    x: $0.x,
                    y: $0.y,
                    width: $0.width,
                    height: $0.height,
                    isPrimary: $0.isPrimary,
                    isHdr: $0.isHdr
                )
            },
            activeMonitor: caps.activeMonitor,
            activeTransport: activeTransport,
            tokenRole: caps.tokenRole.map(UniFfiCoreBridge.mapTokenRole),
            tokenLabel: caps.tokenLabel,
            tokenExpiresAt: caps.tokenExpiresAt,
            inputAllowed: caps.inputAllowed,
            clipboardAllowed: caps.clipboardAllowed,
            filesAllowed: caps.filesAllowed,
            audioSupported: caps.audioSupported,
            audioAllowed: caps.audioAllowed,
            cursorShapeSupported: caps.cursorShapeSupported,
            multiMonitorSupported: caps.multiMonitorSupported,
            videoH264Supported: caps.videoH264Supported,
            videoHevcSupported: caps.videoHevcSupported,
            relativeMouseSupported: caps.relativeMouseSupported,
            touchInputSupported: caps.touchInputSupported,
            mobileAbrSupported: caps.mobileAbrSupported,
            hostMacAddress: caps.hostMacAddress,
            privacyCurtainSupported: caps.privacyCurtainSupported,
            privacyCurtainActive: caps.privacyCurtainActive,
            remoteShellSupported: caps.remoteShellSupported,
            fileBrowserSupported: caps.fileBrowserSupported
        )
        target?.onReady(mapped)
    }

    func onVideoFrame(frame: MobileVideoFrame) {
        target?.onVideoFrame(
            VideoFrameModel(
                monitorIndex: frame.monitorIndex,
                codec: UniFfiCoreBridge.mapActiveCodec(frame.codec),
                width: frame.width,
                height: frame.height,
                seq: frame.seq,
                isKeyframe: frame.isKeyframe,
                bitrateKbps: frame.bitrateKbps,
                annexB: frame.annexB
            )
        )
    }

    func onTileOverlay(overlay: MobileTileOverlay) {
        target?.onTileOverlay(
            TileOverlayModel(
                monitorIndex: overlay.monitorIndex,
                frameWidth: overlay.frameWidth,
                frameHeight: overlay.frameHeight,
                seq: overlay.seq,
                isFullFrame: overlay.isFullFrame,
                moves: overlay.moves.map {
                    MoveRectModel(
                        srcX: $0.srcX,
                        srcY: $0.srcY,
                        dstX: $0.dstX,
                        dstY: $0.dstY,
                        width: $0.width,
                        height: $0.height
                    )
                },
                tiles: overlay.tiles.map {
                    TilePatchModel(x: $0.x, y: $0.y, width: $0.width, height: $0.height, rgba: $0.rgba)
                }
            )
        )
    }

    func onRgbaFrame(frame: MobileRgbaFrame) {
        target?.onRgbaFrame(
            RgbaFrameModel(
                monitorIndex: frame.monitorIndex,
                width: frame.width,
                height: frame.height,
                seq: frame.seq,
                rgba: frame.rgba
            )
        )
    }

    func onCursorShape(cursor: MobileCursorShape) {
        target?.onCursorShape(
            CursorShapeModel(
                shapeId: cursor.shapeId,
                visible: cursor.visible,
                standardKind: cursor.standardKind,
                width: cursor.width,
                height: cursor.height,
                hotspotX: cursor.hotspotX,
                hotspotY: cursor.hotspotY,
                rgba: cursor.rgba
            )
        )
    }

    func onAudioPacket(packet: MobileAudioPacket) {
        switch packet {
        case .opus(let seq, let payload):
            target?.onAudioPacket(.opus(seq: seq, payload: payload))
        case .pcmStereo48k(let seq, let samples):
            target?.onAudioPacket(.pcmStereo48k(seq: seq, samples: samples))
        }
    }

    func onAudioStatus(status: MobileAudioStatus) {
        target?.onAudioStatus(
            AudioStatusModel(
                supported: status.supported,
                allowed: status.allowed,
                active: status.active,
                message: status.message
            )
        )
    }

    func onMonitorsChanged(monitors: [MobileMonitorInfo], activeMonitor: UInt32, width: UInt32, height: UInt32) {
        let mapped = monitors.map {
            MonitorInfoModel(
                index: $0.index,
                name: $0.name,
                x: $0.x,
                y: $0.y,
                width: $0.width,
                height: $0.height,
                isPrimary: $0.isPrimary,
                isHdr: $0.isHdr
            )
        }
        target?.onMonitorsChanged(monitors: mapped, activeMonitor: activeMonitor, width: width, height: height)
    }

    func onClipboardText(text: String) {
        target?.onClipboardText(text)
    }

    func onClipboardImage(pngBytes: Data, width: UInt32, height: UInt32) {
        target?.onClipboardImage(pngBytes: pngBytes, width: width, height: height)
    }

    func onTelemetry(telemetry: MobileTelemetry) {
        target?.onTelemetry(
            SessionTelemetryModel(
                rttMs: telemetry.rttMs,
                fps: telemetry.fps,
                rxBytesPerSec: telemetry.rxBytesPerSec,
                audioBytesPerSec: telemetry.audioBytesPerSec,
                hostCpuPercent: telemetry.hostCpuPercent,
                hostRamUsedMb: telemetry.hostRamUsedMb,
                hostRamTotalMb: telemetry.hostRamTotalMb,
                hostRamPercent: telemetry.hostRamPercent,
                quicLostPackets: telemetry.quicLostPackets,
                quicCwndBytes: telemetry.quicCwndBytes
            )
        )
    }

    func onVideoCodecStatus(status: MobileVideoCodecStatus) {
        target?.onVideoCodecStatus(
            VideoCodecStatusModel(
                activeCodec: UniFfiCoreBridge.mapActiveCodec(status.activeCodec),
                hardwareAccelerated: status.hardwareAccelerated,
                encoderName: status.encoderName,
                targetBitrateKbps: status.targetBitrateKbps,
                losslessTextRefinement: status.losslessTextRefinement,
                h264Supported: status.h264Supported,
                hevcSupported: status.hevcSupported,
                hdrActive: status.hdrActive,
                lowBandwidthProfile: status.lowBandwidthProfile,
                effectiveFps: status.effectiveFps
            )
        )
    }

    // M27 power-user callbacks (wired cleanly when M27 sheets mount)
    func onGamepadStatus(status: MobileGamepadStatus) {}
    func onPrivacyCurtainStatus(status: MobilePrivacyCurtainStatus) {}
    func onAnnotationStatus(status: MobileAnnotationStatus) {}
    func onSupportChat(message: MobileSupportChatMessage) {}
    func onShellEvent(event: MobileShellEvent) {}
    func onFileTransferAck(ack: MobileFileTransferAck) {}
    func onDisplayModeUpdate(response: MobileDisplayModeResponse) {}

    func onError(message: String) {
        target?.onError(message)
    }
}

/// Live `DesktopSessionDriverProtocol` wrapping UniFFI `MobileDesktopSession`.
final class UniFfiSessionDriver: DesktopSessionDriverProtocol, @unchecked Sendable {
    private let session: MobileDesktopSession

    private init(session: MobileDesktopSession) {
        self.session = session
    }

    static func connect(spec: HostConnectionSpec, observer: DesktopSessionObserverProtocol) throws -> UniFfiSessionDriver {
        let h = spec.host
        let s = spec.secrets
        let sshCfg: MobileSshTunnelConfig? = h.sshTunnel.map { ssh in
            MobileSshTunnelConfig(
                enabled: ssh.enabled,
                jumpHost: ssh.jumpHost,
                jumpPort: ssh.jumpPort,
                username: ssh.username,
                authMethod: ssh.authMethod == .password ? .password : .privateKey,
                privateKeyPem: s.sshPrivateKeyPem,
                keyPassphrase: s.sshKeyPassphrase,
                password: s.sshPassword,
                pinnedHostKeySha256: ssh.pinnedHostKeySha256,
                useKnownHosts: ssh.useKnownHosts
            )
        }
        let initialVideo = MobileVideoCodecConfig(
            mode: (spec.hardwareVideoH264 || spec.hardwareVideoHevc) ? .auto : .tiles,
            maxBitrateKbps: 0,
            losslessTextRefinement: true,
            hdrToneMap: .aces,
            minBitrateKbps: h.enableMobileAbr ? 300 : 0,
            maxFps: 0,
            keyframeIntervalSecs: 0,
            lowBandwidthProfile: h.enableMobileAbr
        )
        let config = MobileHostConfig(
            protocol: UniFfiCoreBridge.toFfiProtocol(h.`protocol`),
            hostname: h.hostname,
            port: h.port,
            name: h.name,
            username: h.username,
            password: s.passwordOrToken,
            domain: h.domain,
            rdpSecurity: UniFfiCoreBridge.toFfiRdpSecurity(h.rdpSecurity),
            ignoreCert: h.ignoreCert,
            pinnedCertSha256: h.pinnedCertSha256,
            transportMode: UniFfiCoreBridge.toFfiTransportPref(h.transportMode),
            width: h.width ?? 1920,
            height: h.height ?? 1080,
            dpi: h.dpi ?? 96,
            enableAudio: h.enableAudio,
            sshTunnel: sshCfg,
            clientName: spec.clientName,
            hardwareVideoH264: spec.hardwareVideoH264,
            hardwareVideoHevc: spec.hardwareVideoHevc,
            multiMonitorVideo: false,
            initialVideoConfig: initialVideo,
            autoReconnect: spec.autoReconnect,
            enableTouchInput: spec.enableTouchInput,
            enableGamepad: spec.enableGamepad,
            enableMobileAbr: h.enableMobileAbr
        )
        let adapter = UniFfiObserverAdapter(target: observer)
        do {
            let nativeSession = try MobileDesktopSession.connect(config: config, observer: adapter)
            return UniFfiSessionDriver(session: nativeSession)
        } catch {
            throw mapMobileError(error)
        }
    }

    func disconnect() { session.disconnect() }
    func setNetworkChanged() { session.setNetworkChanged() }

    func sendMouse(x: Int32, y: Int32, buttonMask: UInt32) {
        session.sendMouse(x: x, y: y, buttonMask: buttonMask)
    }

    func sendWheel(x: Int32, y: Int32, buttonMask: UInt32, deltaY: Int16, deltaX: Int16) {
        session.sendWheel(x: x, y: y, buttonMask: buttonMask, deltaY: deltaY, deltaX: deltaX)
    }

    func sendMonitorMouse(monitorIndex: UInt32, x: Int32, y: Int32, buttonMask: UInt32, deltaY: Int16, deltaX: Int16) {
        session.sendMonitorMouse(
            monitorIndex: monitorIndex,
            x: x,
            y: y,
            buttonMask: buttonMask,
            deltaY: deltaY,
            deltaX: deltaX
        )
    }

    @discardableResult
    func sendRelativeMouse(dx: Int32, dy: Int32, buttonMask: UInt8, deltaY: Int16, deltaX: Int16) -> Bool {
        session.sendRelativeMouse(dx: dx, dy: dy, buttonMask: buttonMask, deltaY: deltaY, deltaX: deltaX)
    }

    func sendTouchEvent(monitorIndex: UInt32, contacts: [TouchContactModel]) throws {
        let ffiContacts = contacts.map { c -> MobileTouchContact in
            let phase: MobileTouchPhase
            switch c.phase {
            case .down: phase = .down
            case .move: phase = .move
            case .up: phase = .up
            case .cancel: phase = .cancel
            }
            return MobileTouchContact(
                contactId: c.contactId,
                phase: phase,
                flags: c.flags,
                x: c.x,
                y: c.y,
                contactWidth: c.contactWidth,
                contactHeight: c.contactHeight,
                pressure: c.pressure
            )
        }
        do {
            try session.sendTouchEvent(monitorIndex: monitorIndex, contacts: ffiContacts)
        } catch {
            throw mapMobileError(error)
        }
    }

    func sendKey(keysym: UInt32, pressed: Bool) {
        session.sendKey(keysym: keysym, pressed: pressed)
    }

    func sendKeyName(_ keyName: String, pressed: Bool) throws {
        do {
            try session.sendKeyName(keyName: keyName, pressed: pressed)
        } catch {
            throw mapMobileError(error)
        }
    }

    func sendText(_ text: String) {
        session.sendText(text: text)
    }

    func sendHotkey(_ keys: [String]) throws {
        do {
            try session.sendHotkey(keys: keys)
        } catch {
            throw mapMobileError(error)
        }
    }

    func sendClipboardText(_ text: String) {
        session.sendClipboardText(text: text)
    }

    func selectMonitor(_ monitorIndex: UInt32) {
        session.selectMonitor(monitorIndex: monitorIndex)
    }

    func requestKeyframe() {
        session.requestKeyframe()
    }

    func setAudioEnabled(_ enabled: Bool) {
        session.setAudioEnabled(enabled: enabled)
    }

    func setVideoCodecConfig(_ config: VideoCodecConfigModel) throws {
        let ffi = MobileVideoCodecConfig(
            mode: UniFfiCoreBridge.toFfiCodecMode(config.mode),
            maxBitrateKbps: config.maxBitrateKbps,
            losslessTextRefinement: config.losslessTextRefinement,
            hdrToneMap: config.hdrToneMap == .reinhard ? .reinhard : .aces,
            minBitrateKbps: config.minBitrateKbps,
            maxFps: config.maxFps,
            keyframeIntervalSecs: config.keyframeIntervalSecs,
            lowBandwidthProfile: config.lowBandwidthProfile
        )
        do {
            try session.setVideoCodecConfig(config: ffi)
        } catch {
            throw mapMobileError(error)
        }
    }

    func reportVideoDecodeOk() {
        session.reportVideoDecodeOk()
    }

    @discardableResult
    func reportVideoDecodeError(monitorIndex: UInt32) throws -> VideoCodecModeModel {
        do {
            let mode = try session.reportVideoDecodeError(monitorIndex: monitorIndex)
            return UniFfiCoreBridge.mapCodecMode(mode)
        } catch {
            throw mapMobileError(error)
        }
    }
}
