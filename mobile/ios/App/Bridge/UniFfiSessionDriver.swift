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
            clipboardImageSupported: caps.clipboardImageSupported,
            cursorShapeSupported: caps.cursorShapeSupported,
            multiMonitorSupported: caps.multiMonitorSupported,
            fileTransferV2Supported: caps.fileTransferV2Supported,
            maxChunkedFileBytes: caps.maxChunkedFileBytes,
            powerActionsSupported: caps.powerActionsSupported,
            powerActionsAllowed: caps.powerActionsAllowed,
            videoH264Supported: caps.videoH264Supported,
            videoHevcSupported: caps.videoHevcSupported,
            relativeMouseSupported: caps.relativeMouseSupported,
            penInputSupported: caps.penInputSupported,
            touchInputSupported: caps.touchInputSupported,
            gamepadSupported: caps.gamepadSupported,
            gamepadAllowed: caps.gamepadAllowed,
            gamepadDriverAvailable: caps.gamepadDriverAvailable,
            mobileAbrSupported: caps.mobileAbrSupported,
            hostMacAddress: caps.hostMacAddress,
            displayResizeSupported: caps.displayResizeSupported,
            displayResizeAllowed: caps.displayResizeAllowed,
            privacyCurtainSupported: caps.privacyCurtainSupported,
            privacyCurtainAllowed: caps.privacyCurtainAllowed,
            privacyCurtainActive: caps.privacyCurtainActive,
            privacyCurtainLocalInputLocked: caps.privacyCurtainLocalInputLocked,
            annotationsSupported: caps.annotationsSupported,
            annotationsAllowed: caps.annotationsAllowed,
            supportChatSupported: caps.supportChatSupported,
            supportChatAllowed: caps.supportChatAllowed,
            remoteShellSupported: caps.remoteShellSupported,
            remoteShellAllowed: caps.remoteShellAllowed,
            fileBrowserSupported: caps.fileBrowserSupported,
            fileBrowserAllowed: caps.fileBrowserAllowed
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

    func onGamepadStatus(status: MobileGamepadStatus) {
        let kind: GamepadStatusKindModel
        switch status.kind {
        case .policy: kind = .policy
        case .slotState: kind = .slotState
        case .rumble: kind = .rumble
        case .error: kind = .error
        }
        let driverState: GamepadDriverStateModel
        switch status.driverState {
        case .notInstalled: driverState = .notInstalled
        case .ready: driverState = .ready
        case .error: driverState = .error
        }
        target?.onGamepadStatus(
            GamepadStatusModel(
                kind: kind,
                allowed: status.allowed,
                driverState: driverState,
                slot: status.slot,
                connected: status.connected,
                activeSlotsMask: status.activeSlotsMask,
                ledNumber: status.ledNumber,
                largeMotor: status.largeMotor,
                smallMotor: status.smallMotor,
                errorCode: status.errorCode,
                message: status.message
            )
        )
    }

    func onPrivacyCurtainStatus(status: MobilePrivacyCurtainStatus) {
        target?.onPrivacyCurtainStatus(
            PrivacyCurtainStatusModel(
                allowed: status.allowed,
                active: status.active,
                localInputLocked: status.localInputLocked,
                message: status.message,
                error: status.error
            )
        )
    }

    func onAnnotationStatus(status: MobileAnnotationStatus) {
        target?.onAnnotationStatus(
            AnnotationStatusModel(
                allowed: status.allowed,
                active: status.active,
                capturedInVideo: status.capturedInVideo,
                message: status.message,
                error: status.error
            )
        )
    }

    func onSupportChat(message: MobileSupportChatMessage) {
        target?.onSupportChat(
            SupportChatMessageModel(
                id: message.id,
                sender: message.sender,
                senderName: message.senderName,
                text: message.text,
                timestampMs: message.timestampMs,
                clientMsgId: message.clientMsgId
            )
        )
    }

    func onShellEvent(event: MobileShellEvent) {
        let mapped: ShellEventModel
        switch event {
        case .opened(let shellId, let shellKind, let shellLabel, let cwd):
            mapped = .opened(
                shellId: shellId,
                shellKind: UniFfiSessionDriver.mapShellKind(shellKind),
                shellLabel: shellLabel,
                cwd: cwd
            )
        case .output(let shellId, let data):
            mapped = .output(shellId: shellId, data: data)
        case .exited(let shellId, let exitCode, let reason):
            mapped = .exited(shellId: shellId, exitCode: exitCode, reason: reason)
        case .policyChanged(let allowed, let message):
            mapped = .policyChanged(allowed: allowed, message: message)
        case .error(let shellId, let message):
            mapped = .error(shellId: shellId, message: message)
        case .sessionDisconnected(let reason):
            mapped = .sessionDisconnected(reason: reason)
        }
        target?.onShellEvent(mapped)
    }

    func onFileTransferAck(ack: MobileFileTransferAck) {
        target?.onFileTransferAck(
            FileTransferAckModel(
                filename: ack.filename,
                ok: ack.ok,
                savedPath: ack.savedPath,
                error: ack.error
            )
        )
    }

    func onDisplayModeUpdate(response: MobileDisplayModeResponse) {
        target?.onDisplayModeUpdate(UniFfiSessionDriver.mapDisplayModeResponse(response))
    }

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
        // Start sessions at full desktop quality (60 FPS, full ABR ceiling) so Wi-Fi & Tailscale
        // LAN links stay crisp and low-latency; NetworkPathWatcher dynamically engages cellular
        // `lowBandwidthProfile` (300 kbps floor) only when actually on Cellular (4G/5G).
        let initialVideo = MobileVideoCodecConfig(
            mode: (spec.hardwareVideoH264 || spec.hardwareVideoHevc) ? .auto : .tiles,
            maxBitrateKbps: 0,
            losslessTextRefinement: true,
            hdrToneMap: .aces,
            minBitrateKbps: 0,
            maxFps: 0,
            keyframeIntervalSecs: 0,
            lowBandwidthProfile: false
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

    func sendGamepadEvent(_ report: GamepadReportModel) throws {
        let ffi = MobileGamepadReport(
            slot: report.slot,
            connected: report.connected,
            buttons: report.buttons,
            leftTrigger: report.leftTrigger,
            rightTrigger: report.rightTrigger,
            thumbLx: report.thumbLx,
            thumbLy: report.thumbLy,
            thumbRx: report.thumbRx,
            thumbRy: report.thumbRy,
            seq: report.seq
        )
        do {
            try session.sendGamepadEvent(report: ffi)
        } catch {
            throw mapMobileError(error)
        }
    }

    @discardableResult
    func sendPenEvent(_ event: PenEventModel) -> Bool {
        let phase: MobilePenPhase
        switch event.phase {
        case .hoverEnter: phase = .hoverEnter
        case .hoverMove: phase = .hoverMove
        case .down: phase = .down
        case .move: phase = .move
        case .up: phase = .up
        case .hoverLeave: phase = .hoverLeave
        case .cancel: phase = .cancel
        }
        let ffi = MobilePenEvent(
            monitorIndex: event.monitorIndex,
            x: event.x,
            y: event.y,
            phase: phase,
            penFlags: event.penFlags,
            pressure: event.pressure,
            tiltX: event.tiltX,
            tiltY: event.tiltY,
            rotation: event.rotation
        )
        return session.sendPenEvent(event: ffi)
    }

    func sendClipboardImage(pngBytes: Data) throws {
        do {
            try session.sendClipboardImage(pngBytes: pngBytes)
        } catch {
            throw mapMobileError(error)
        }
    }

    func setPrivacyCurtain(enabled: Bool, lockLocalInput: Bool) throws {
        do {
            try session.setPrivacyCurtain(enabled: enabled, lockLocalInput: lockLocalInput)
        } catch {
            throw mapMobileError(error)
        }
    }

    @discardableResult
    func sendLaserMove(monitorIndex: UInt32, x: Int32, y: Int32, colorRgb: UInt32) -> Bool {
        session.sendLaserMove(monitorIndex: monitorIndex, x: x, y: y, colorRgb: colorRgb)
    }

    @discardableResult
    func sendLaserOff() -> Bool {
        session.sendLaserOff()
    }

    @discardableResult
    func sendAnnotationStroke(
        strokeId: UInt64,
        monitorIndex: UInt32,
        colorRgb: UInt32,
        thicknessPx: UInt8,
        points: [AnnotationPointModel],
        finished: Bool
    ) -> Bool {
        let ffiPoints = points.map { MobileAnnotationPoint(x: $0.x, y: $0.y) }
        return session.sendAnnotationStroke(
            strokeId: strokeId,
            monitorIndex: monitorIndex,
            colorRgb: colorRgb,
            thicknessPx: thicknessPx,
            points: ffiPoints,
            finished: finished
        )
    }

    @discardableResult
    func sendAnnotationClear() -> Bool {
        session.sendAnnotationClear()
    }

    func sendSupportChat(text: String, clientMsgId: String?) throws {
        do {
            try session.sendSupportChat(text: text, clientMsgId: clientMsgId)
        } catch {
            throw mapMobileError(error)
        }
    }

    func shellOpen(shellId: UInt32, kind: RemoteShellKindModel, cols: UInt16, rows: UInt16, initialCwd: String?) throws {
        do {
            try session.shellOpen(
                shellId: shellId,
                kind: Self.toFfiShellKind(kind),
                cols: cols,
                rows: rows,
                initialCwd: initialCwd
            )
        } catch {
            throw mapMobileError(error)
        }
    }

    func shellResize(shellId: UInt32, cols: UInt16, rows: UInt16) throws {
        do {
            try session.shellResize(shellId: shellId, cols: cols, rows: rows)
        } catch {
            throw mapMobileError(error)
        }
    }

    func shellClose(shellId: UInt32) throws {
        do {
            try session.shellClose(shellId: shellId)
        } catch {
            throw mapMobileError(error)
        }
    }

    func shellSendInput(shellId: UInt32, data: Data) throws {
        do {
            try session.shellSendInput(shellId: shellId, data: data)
        } catch {
            throw mapMobileError(error)
        }
    }

    func requestPowerAction(_ action: PowerActionKindModel) async throws -> PowerActionResultModel {
        let ffiAction: MobilePowerAction
        switch action {
        case .lock: ffiAction = .lock
        case .sleep: ffiAction = .sleep
        case .restart: ffiAction = .restart
        }
        do {
            let res = try await session.requestPowerAction(action: ffiAction)
            let mappedAction: PowerActionKindModel
            switch res.action {
            case .lock: mappedAction = .lock
            case .sleep: mappedAction = .sleep
            case .restart: mappedAction = .restart
            }
            return PowerActionResultModel(ok: res.ok, action: mappedAction, message: res.message, error: res.error)
        } catch {
            throw mapMobileError(error)
        }
    }

    func requestDisplayModes(monitorIndex: UInt32) async throws -> DisplayModeResponseModel {
        do {
            let res = try await session.requestDisplayModes(monitorIndex: monitorIndex)
            return Self.mapDisplayModeResponse(res)
        } catch {
            throw mapMobileError(error)
        }
    }

    func applyDisplayMode(
        monitorIndex: UInt32,
        width: UInt32,
        height: UInt32,
        refreshHz: UInt32?,
        dpiScalePct: UInt32?,
        autoRestoreOnDisconnect: Bool
    ) async throws -> DisplayModeResponseModel {
        do {
            let res = try await session.applyDisplayMode(
                monitorIndex: monitorIndex,
                width: width,
                height: height,
                refreshHz: refreshHz,
                dpiScalePct: dpiScalePct,
                autoRestoreOnDisconnect: autoRestoreOnDisconnect
            )
            return Self.mapDisplayModeResponse(res)
        } catch {
            throw mapMobileError(error)
        }
    }

    func confirmDisplayMode(monitorIndex: UInt32) async throws -> DisplayModeResponseModel {
        do {
            let res = try await session.confirmDisplayMode(monitorIndex: monitorIndex)
            return Self.mapDisplayModeResponse(res)
        } catch {
            throw mapMobileError(error)
        }
    }

    func restoreDisplayMode(monitorIndex: UInt32) async throws -> DisplayModeResponseModel {
        do {
            let res = try await session.restoreDisplayMode(monitorIndex: monitorIndex)
            return Self.mapDisplayModeResponse(res)
        } catch {
            throw mapMobileError(error)
        }
    }

    func browseRemoteRoots() async throws -> FileBrowserResponseModel {
        do {
            return Self.mapFileBrowserResponse(try await session.browseRemoteRoots())
        } catch {
            throw mapMobileError(error)
        }
    }

    func browseRemoteDir(path: String) async throws -> FileBrowserResponseModel {
        do {
            return Self.mapFileBrowserResponse(try await session.browseRemoteDir(path: path))
        } catch {
            throw mapMobileError(error)
        }
    }

    func createRemoteDir(parentPath: String, name: String) async throws -> FileBrowserResponseModel {
        do {
            return Self.mapFileBrowserResponse(try await session.createRemoteDir(parentPath: parentPath, name: name))
        } catch {
            throw mapMobileError(error)
        }
    }

    func renameRemoteEntry(path: String, newName: String) async throws -> FileBrowserResponseModel {
        do {
            return Self.mapFileBrowserResponse(try await session.renameRemoteEntry(path: path, newName: newName))
        } catch {
            throw mapMobileError(error)
        }
    }

    func deleteRemoteEntry(path: String) async throws -> FileBrowserResponseModel {
        do {
            return Self.mapFileBrowserResponse(try await session.deleteRemoteEntry(path: path))
        } catch {
            throw mapMobileError(error)
        }
    }

    func walkRemoteFolder(baseDir: String?, folderName: String, cursor: UInt32, maxEntries: UInt16) async throws -> FileBrowserResponseModel {
        do {
            return Self.mapFileBrowserResponse(
                try await session.walkRemoteFolder(
                    baseDir: baseDir,
                    folderName: folderName,
                    cursor: cursor,
                    maxEntries: maxEntries
                )
            )
        } catch {
            throw mapMobileError(error)
        }
    }

    func allocateTransferId() -> UInt64 {
        session.allocateTransferId()
    }

    func uploadFileChunked(
        transferId: UInt64,
        localPath: String,
        filename: String,
        remoteDir: String?,
        relativePath: String?,
        observer: FileTransferObserverProtocol?
    ) async throws -> ChunkedTransferResultModel {
        let adapter = observer.map(UniFfiFileTransferObserverAdapter.init)
        do {
            let res = try await session.uploadFileChunked(
                transferId: transferId,
                localPath: localPath,
                filename: filename,
                remoteDir: remoteDir,
                relativePath: relativePath,
                observer: adapter
            )
            return ChunkedTransferResultModel(
                transferId: res.transferId,
                bytesTransferred: res.bytesTransferred,
                totalBytes: res.totalBytes,
                savedPath: res.savedPath,
                sha256Hex: res.sha256Hex,
                resumedFromBytes: res.resumedFromBytes
            )
        } catch {
            throw mapMobileError(error)
        }
    }

    func downloadFileChunked(
        transferId: UInt64,
        remoteFilename: String,
        remoteDir: String?,
        localDestPath: String,
        observer: FileTransferObserverProtocol?
    ) async throws -> ChunkedTransferResultModel {
        let adapter = observer.map(UniFfiFileTransferObserverAdapter.init)
        do {
            let res = try await session.downloadFileChunked(
                transferId: transferId,
                remoteFilename: remoteFilename,
                remoteDir: remoteDir,
                localDestPath: localDestPath,
                observer: adapter
            )
            return ChunkedTransferResultModel(
                transferId: res.transferId,
                bytesTransferred: res.bytesTransferred,
                totalBytes: res.totalBytes,
                savedPath: res.savedPath,
                sha256Hex: res.sha256Hex,
                resumedFromBytes: res.resumedFromBytes
            )
        } catch {
            throw mapMobileError(error)
        }
    }

    func cancelFileTransfer(transferId: UInt64) throws {
        do {
            try session.cancelFileTransfer(transferId: transferId)
        } catch {
            throw mapMobileError(error)
        }
    }

    // MARK: - M27 Type Converters

    static func mapShellKind(_ kind: MobileRemoteShellKind) -> RemoteShellKindModel {
        switch kind {
        case .powerShell: return .powerShell
        case .windowsPowerShell: return .windowsPowerShell
        case .cmd: return .cmd
        }
    }

    static func toFfiShellKind(_ kind: RemoteShellKindModel) -> MobileRemoteShellKind {
        switch kind {
        case .powerShell: return .powerShell
        case .windowsPowerShell: return .windowsPowerShell
        case .cmd: return .cmd
        }
    }

    static func mapDisplayModeResponse(_ r: MobileDisplayModeResponse) -> DisplayModeResponseModel {
        DisplayModeResponseModel(
            ok: r.ok,
            monitorIndex: r.monitorIndex,
            currentMode: r.currentMode.map { DisplayModeEntryModel(width: $0.width, height: $0.height, refreshHz: $0.refreshHz) },
            currentDpiScalePct: r.currentDpiScalePct,
            supportedModes: r.supportedModes.map { DisplayModeEntryModel(width: $0.width, height: $0.height, refreshHz: $0.refreshHz) },
            modified: r.modified,
            awaitingConfirm: r.awaitingConfirm,
            error: r.error
        )
    }

    static func mapFileBrowserResponse(_ r: MobileFileBrowserResponse) -> FileBrowserResponseModel {
        FileBrowserResponseModel(
            ok: r.ok,
            allowed: r.allowed,
            roots: r.roots.map { FileBrowserRootModel(label: $0.label, path: $0.path) },
            currentPath: r.currentPath,
            parentPath: r.parentPath,
            entries: r.entries.map {
                FileBrowserEntryModel(
                    name: $0.name,
                    isDir: $0.isDir,
                    size: $0.size,
                    modifiedMs: $0.modifiedMs,
                    readonly: $0.readonly
                )
            },
            walkFiles: r.walkFiles.map {
                WalkFileEntryModel(relativePath: $0.relativePath, size: $0.size, modifiedMs: $0.modifiedMs)
            },
            walkEmptyDirs: r.walkEmptyDirs,
            nextCursor: r.nextCursor,
            truncated: r.truncated,
            message: r.message,
            error: r.error
        )
    }
}

private final class UniFfiFileTransferObserverAdapter: MobileFileTransferObserver, @unchecked Sendable {
    private let target: FileTransferObserverProtocol

    init(target: FileTransferObserverProtocol) {
        self.target = target
    }

    func onProgress(transferId: UInt64, bytesTransferred: UInt64, totalBytes: UInt64) {
        target.onProgress(transferId: transferId, bytesTransferred: bytesTransferred, totalBytes: totalBytes)
    }

    func onCompleted(transferId: UInt64, savedPath: String?, sha256Hex: String?) {
        target.onCompleted(transferId: transferId, savedPath: savedPath, sha256Hex: sha256Hex)
    }

    func onFailed(transferId: UInt64, cancelled: Bool, detail: String) {
        target.onFailed(transferId: transferId, cancelled: cancelled, detail: detail)
    }
}
