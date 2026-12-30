import Foundation
import VersyxDeskLogic

// Module-level free-function trampolines into UniFFI-generated `versyxdesk_mobile_core.swift`
// (compiled directly into the `VersyxDesk` app target). Keeping trampolines at file scope
// prevents name collisions with `UniFfiCoreBridge` instance methods regardless of module name.
private func ffiInitMobileCore() -> String { initMobileCore() }
private func ffiMobileCoreVersion() -> String { mobileCoreVersion() }
private func ffiParseVersyxUri(_ raw: String) throws -> MobileVersyxUri { try parseVersyxUri(raw: raw) }
private func ffiNormalizeCertFingerprint(_ raw: String) throws -> String { try normalizeCertFingerprint(raw: raw) }
private func ffiDiscoverNearbyHosts(_ timeoutMs: UInt64) async -> [MobileDiscoveredHost] { await discoverNearbyHosts(timeoutMs: timeoutMs) }
private func ffiProbeHostsReachability(_ targets: [MobileReachabilityTarget], _ timeoutMs: UInt64?) async -> [MobileHostReachability] {
    await probeHostsReachability(targets: targets, timeoutMs: timeoutMs)
}
private func ffiProbeSshHostKey(_ jumpHost: String, _ jumpPort: UInt16, _ timeoutMs: UInt64) async throws -> MobileSshHostKeyProbe {
    try await probeSshHostKey(jumpHost: jumpHost, jumpPort: jumpPort, timeoutMs: timeoutMs)
}
private func ffiSendWakeOnLan(_ macAddress: String, _ broadcastOverride: String?) throws -> MobileWolResult {
    try sendWakeOnLan(macAddress: macAddress, broadcastOverride: broadcastOverride)
}
private func ffiDecryptBackupArchive(_ rawBytes: Data, _ passphrase: String) throws -> MobileBackupImport {
    try decryptBackupArchive(rawBytes: rawBytes, passphrase: passphrase)
}
private func ffiCreateEncryptedBackupArchive(_ request: MobileBackupExportRequest, _ passphrase: String) throws -> Data {
    try createEncryptedBackupArchive(request: request, passphrase: passphrase)
}
private func ffiParseAnnexBAccessUnit(_ codec: MobileActiveVideoCodec, _ annexB: Data) throws -> MobileParsedAccessUnit {
    try parseAnnexBAccessUnit(codec: codec, annexB: annexB)
}
private func ffiComputeViewportLayout(
    viewportW: Float,
    viewportH: Float,
    desktopW: UInt32,
    desktopH: UInt32,
    scaleMode: MobileViewportScaleMode,
    zoom: Float,
    panX: Float,
    panY: Float,
    bottomInsetH: Float
) -> MobileViewportLayout {
    computeViewportLayout(
        viewportW: viewportW,
        viewportH: viewportH,
        desktopW: desktopW,
        desktopH: desktopH,
        scaleMode: scaleMode,
        zoom: zoom,
        panX: panX,
        panY: panY,
        bottomInsetH: bottomInsetH
    )
}
private func ffiComputePinchZoomPan(
    viewportW: Float,
    viewportH: Float,
    desktopW: UInt32,
    desktopH: UInt32,
    scaleMode: MobileViewportScaleMode,
    currentZoom: Float,
    currentPanX: Float,
    currentPanY: Float,
    targetZoom: Float,
    focusX: Float,
    focusY: Float,
    bottomInsetH: Float
) -> MobileViewportTransform {
    computePinchZoomPan(
        viewportW: viewportW,
        viewportH: viewportH,
        desktopW: desktopW,
        desktopH: desktopH,
        scaleMode: scaleMode,
        currentZoom: currentZoom,
        currentPanX: currentPanX,
        currentPanY: currentPanY,
        targetZoom: targetZoom,
        focusX: focusX,
        focusY: focusY,
        bottomInsetH: bottomInsetH
    )
}
private func ffiViewportPointToDesktop(viewX: Float, viewY: Float, layout: MobileViewportLayout) -> MobileDesktopPoint {
    viewportPointToDesktop(viewX: viewX, viewY: viewY, layout: layout)
}
private func ffiComputeKeyboardSafePan(
    viewportW: Float,
    viewportH: Float,
    keyboardInsetH: Float,
    toolbarH: Float,
    cursorDesktopX: Int32,
    cursorDesktopY: Int32,
    layout: MobileViewportLayout
) -> MobileViewportTransform {
    computeKeyboardSafePan(
        viewportW: viewportW,
        viewportH: viewportH,
        keyboardInsetH: keyboardInsetH,
        toolbarH: toolbarH,
        cursorDesktopX: cursorDesktopX,
        cursorDesktopY: cursorDesktopY,
        layout: layout
    )
}
private func ffiDefaultMobileKeyDeck() -> [MobileShortcutButton] { defaultMobileKeyDeck() }
private func ffiValidateKeyDeckEntry(_ entry: MobileShortcutButton) throws -> MobileShortcutButton {
    try validateKeyDeckEntry(entry: entry)
}
private func ffiResolveOsLocale(_ osTag: String) -> String { i18nResolveOsLocale(osTag: osTag) }
private func ffiI18nT(_ localeBcp47: String, _ key: String) throws -> String { try i18nT(localeBcp47: localeBcp47, key: key) }
private func ffiI18nTFmt(_ localeBcp47: String, _ key: String, _ args: [MobileKeyValueArg]) throws -> String {
    try i18nTFmt(localeBcp47: localeBcp47, key: key, args: args)
}

/// Maps UniFFI `MobileError` (PascalCase variants with `detail:` payload verified against
/// `versyxdesk_mobile_core.swift`) into `VersyxDeskLogic.CoreBridgeError`.
func mapMobileError(_ error: Error) -> CoreBridgeError {
    guard let mobileErr = error as? MobileError else {
        return .internalError(error.localizedDescription)
    }
    switch mobileErr {
    case .InvalidArgument(detail: let detail): return .invalidArgument(detail)
    case .Network(detail: let detail): return .network(detail)
    case .TlsCertPinMismatch(detail: let detail): return .tlsCertPinMismatch(detail)
    case .AuthFailed(detail: let detail): return .authFailed(detail)
    case .VaultLocked(detail: let detail): return .vaultLocked(detail)
    case .RateLimited(retryAfterSecs: let retryAfterSecs, detail: let detail):
        return .rateLimited(retryAfterSecs: retryAfterSecs, message: detail)
    case .UnsupportedByHost(detail: let detail): return .unsupportedByHost(detail)
    case .PermissionDenied(detail: let detail): return .permissionDenied(detail)
    case .NotFound(detail: let detail): return .notFound(detail)
    case .Conflict(detail: let detail): return .conflict(detail)
    case .Timeout(detail: let detail): return .timeout(detail)
    case .Disconnected(detail: let detail): return .disconnected(detail)
    case .Codec(detail: let detail): return .codec(detail)
    case .Backup(detail: let detail): return .backup(detail)
    case .Internal(detail: let detail): return .internalError(detail)
    }
}

/// Live `VersyxCoreBridgeProtocol` implementation backed directly by UniFFI-generated
/// `versyxdesk_mobile_core.swift` bindings.
final class UniFfiCoreBridge: VersyxCoreBridgeProtocol, @unchecked Sendable {
    func initializeCore() -> String {
        ffiInitMobileCore()
    }

    func coreVersion() -> String {
        ffiMobileCoreVersion()
    }

    func parseVersyxUri(_ raw: String) throws -> ParsedVersyxUri {
        do {
            switch try ffiParseVersyxUri(raw) {
            case .host(let u):
                return .host(
                    ParsedHostPairing(
                        host: u.host,
                        port: u.port,
                        name: u.name,
                        token: u.token,
                        fingerprintSha256: u.fingerprint,
                        role: u.role.map(Self.mapTokenRole),
                        expiresAtUnix: u.expiresAtUnix
                    )
                )
            case .companion(let u):
                return .companion(
                    ParsedCompanionPairing(
                        host: u.host,
                        port: u.port,
                        fingerprintSha256: u.fingerprint,
                        token: u.token,
                        name: u.name,
                        device: u.device,
                        version: u.version,
                        tunnelSsh: u.tunnelSsh
                    )
                )
            }
        } catch {
            throw mapMobileError(error)
        }
    }

    func normalizeCertFingerprint(_ raw: String) throws -> String {
        do {
            return try ffiNormalizeCertFingerprint(raw)
        } catch {
            throw mapMobileError(error)
        }
    }

    func discoverNearbyHosts(timeoutMs: UInt64) async -> [DiscoveredHostModel] {
        let items = await ffiDiscoverNearbyHosts(timeoutMs)
        return items.map { item in
            DiscoveredHostModel(
                source: item.source == .tailscale ? .tailscale : .lan,
                name: item.name,
                hostname: item.hostname,
                ip: item.ip,
                port: item.port,
                hostVersion: item.hostVersion,
                certFpPrefix: item.certFpPrefix,
                quicEnabled: item.quicEnabled,
                online: item.online,
                hostReady: item.hostReady
            )
        }
    }

    func probeHostsReachability(targets: [ReachabilityTargetModel], timeoutMs: UInt64?) async -> [HostReachabilityModel] {
        let ffiTargets = targets.map { t in
            MobileReachabilityTarget(
                hostId: t.hostId,
                hostname: t.hostname,
                port: t.port,
                hasWolMac: t.hasWolMac,
                sshJumpHost: t.sshJumpHost,
                sshJumpPort: t.sshJumpPort
            )
        }
        let results = await ffiProbeHostsReachability(ffiTargets, timeoutMs)
        return results.map { r in
            let state: HostReachabilityStateModel
            switch r.state {
            case .unknown: state = .unknown
            case .online: state = .online
            case .sleeping: state = .sleeping
            case .offline: state = .offline
            }
            return HostReachabilityModel(
                hostId: r.hostId,
                state: state,
                latencyMs: r.latencyMs,
                checkedAtMs: r.checkedAtMs
            )
        }
    }

    func probeSshHostKey(jumpHost: String, jumpPort: UInt16, timeoutMs: UInt64) async throws -> SshHostKeyProbeModel {
        do {
            let probe = try await ffiProbeSshHostKey(jumpHost, jumpPort, timeoutMs)
            return SshHostKeyProbeModel(
                jumpHost: probe.jumpHost,
                jumpPort: probe.jumpPort,
                algorithm: probe.algorithm,
                fingerprintSha256: probe.fingerprintSha256
            )
        } catch {
            throw mapMobileError(error)
        }
    }

    func sendWakeOnLan(macAddress: String, broadcastOverride: String?) throws -> WolDispatchResult {
        do {
            let res = try ffiSendWakeOnLan(macAddress, broadcastOverride)
            return WolDispatchResult(macAddress: res.macAddress, broadcastTargets: res.broadcastTargets)
        } catch {
            throw mapMobileError(error)
        }
    }

    func decryptBackupArchive(rawBytes: Data, passphrase: String) throws -> BackupImportBundle {
        do {
            let res = try ffiDecryptBackupArchive(rawBytes, passphrase)
            let hosts = res.hosts.map { entry -> BackupHostEntryModel in
                let sshMeta: SshTunnelMetadata? = entry.sshTunnel.map { ssh in
                    SshTunnelMetadata(
                        enabled: ssh.enabled,
                        jumpHost: ssh.jumpHost,
                        jumpPort: ssh.jumpPort,
                        username: ssh.username,
                        authMethod: ssh.authMethod == .password ? .password : .privateKey,
                        pinnedHostKeySha256: ssh.pinnedHostKeySha256,
                        useKnownHosts: ssh.useKnownHosts
                    )
                }
                let meta = SavedHostMetadata(
                    id: entry.id,
                    name: entry.name,
                    description: entry.description,
                    protocol: Self.mapProtocol(entry.`protocol`),
                    hostname: entry.hostname,
                    port: entry.port,
                    username: entry.username,
                    domain: entry.domain,
                    rdpSecurity: Self.mapRdpSecurity(entry.rdpSecurity),
                    ignoreCert: entry.ignoreCert,
                    pinnedCertSha256: entry.pinnedCertSha256,
                    transportMode: Self.mapTransportPref(entry.transportMode),
                    macAddress: entry.macAddress,
                    wolBroadcast: entry.wolBroadcast,
                    width: entry.width,
                    height: entry.height,
                    dpi: entry.dpi,
                    enableAudio: entry.enableAudio,
                    enableMobileAbr: true,
                    sshTunnel: sshMeta,
                    tags: entry.tags,
                    createdAt: entry.createdAt ?? ISO8601DateFormatter().string(from: Date()),
                    updatedAt: entry.updatedAt ?? ISO8601DateFormatter().string(from: Date())
                )
                let secrets = SavedHostSecrets(
                    passwordOrToken: entry.password,
                    sshPassword: entry.sshTunnel?.password,
                    sshPrivateKeyPem: entry.sshTunnel?.privateKeyPem,
                    sshKeyPassphrase: entry.sshTunnel?.keyPassphrase
                )
                return BackupHostEntryModel(metadata: meta, secrets: secrets)
            }
            let deck = res.keyDeck.map {
                ShortcutButtonModel(id: $0.id, label: $0.label, keys: $0.keys, detail: $0.description)
            }
            return BackupImportBundle(
                createdAt: res.createdAt,
                appVersion: res.appVersion,
                hostsCount: res.hostsCount,
                hostsWithSecrets: res.hostsWithSecrets,
                playbooksCount: res.playbooksCount,
                includesHostSecrets: res.includesHostSecrets,
                skippedSandboxHosts: res.skippedSandboxHosts,
                hosts: hosts,
                keyDeck: deck,
                uiLanguage: res.uiLanguage
            )
        } catch {
            throw mapMobileError(error)
        }
    }

    func createEncryptedBackupArchive(payload: BackupExportPayload, passphrase: String) throws -> Data {
        do {
            let ffiHosts = payload.hosts.map { entry -> MobileBackupHostEntry in
                let h = entry.metadata
                let s = entry.secrets
                let sshCfg: MobileSshTunnelConfig? = h.sshTunnel.map { ssh in
                    MobileSshTunnelConfig(
                        enabled: ssh.enabled,
                        jumpHost: ssh.jumpHost,
                        jumpPort: ssh.jumpPort,
                        username: ssh.username,
                        authMethod: ssh.authMethod == .password ? .password : .privateKey,
                        privateKeyPem: payload.includeHostSecrets ? s.sshPrivateKeyPem : nil,
                        keyPassphrase: payload.includeHostSecrets ? s.sshKeyPassphrase : nil,
                        password: payload.includeHostSecrets ? s.sshPassword : nil,
                        pinnedHostKeySha256: ssh.pinnedHostKeySha256,
                        useKnownHosts: ssh.useKnownHosts
                    )
                }
                return MobileBackupHostEntry(
                    id: h.id,
                    name: h.name,
                    description: h.description,
                    protocol: Self.toFfiProtocol(h.`protocol`),
                    hostname: h.hostname,
                    port: h.port,
                    username: h.username,
                    password: payload.includeHostSecrets ? s.passwordOrToken : nil,
                    domain: h.domain,
                    rdpSecurity: Self.toFfiRdpSecurity(h.rdpSecurity),
                    ignoreCert: h.ignoreCert,
                    pinnedCertSha256: h.pinnedCertSha256,
                    transportMode: Self.toFfiTransportPref(h.transportMode),
                    macAddress: h.macAddress,
                    wolBroadcast: h.wolBroadcast,
                    width: h.width,
                    height: h.height,
                    dpi: h.dpi,
                    enableAudio: h.enableAudio,
                    sshTunnel: sshCfg,
                    tags: h.tags,
                    createdAt: h.createdAt,
                    updatedAt: h.updatedAt
                )
            }
            let ffiDeck = payload.keyDeck.map {
                MobileShortcutButton(id: $0.id, label: $0.label, keys: $0.keys, description: $0.detail)
            }
            let req = MobileBackupExportRequest(
                includeHostSecrets: payload.includeHostSecrets,
                hosts: ffiHosts,
                keyDeck: ffiDeck,
                uiLanguage: payload.uiLanguage
            )
            return try ffiCreateEncryptedBackupArchive(req, passphrase)
        } catch {
            throw mapMobileError(error)
        }
    }

    func parseAnnexBAccessUnit(codec: ActiveVideoCodecModel, annexB: Data) throws -> ParsedAccessUnitModel {
        do {
            let ffiCodec = Self.toFfiActiveCodec(codec)
            let parsed = try ffiParseAnnexBAccessUnit(ffiCodec, annexB)
            return ParsedAccessUnitModel(
                codec: Self.mapActiveCodec(parsed.codec),
                vps: parsed.vps,
                sps: parsed.sps,
                pps: parsed.pps,
                avccSampleData: parsed.avccSampleData,
                isIdr: parsed.isIdr,
                hasParameterSets: parsed.hasParameterSets,
                vclNalCount: parsed.vclNalCount,
                totalNalCount: parsed.totalNalCount
            )
        } catch {
            throw mapMobileError(error)
        }
    }

    func computeViewportLayout(
        viewportW: Float,
        viewportH: Float,
        desktopW: UInt32,
        desktopH: UInt32,
        scaleMode: ViewportScaleModeModel,
        zoom: Float,
        panX: Float,
        panY: Float,
        bottomInsetH: Float
    ) -> ViewportLayoutModel {
        let l = ffiComputeViewportLayout(
            viewportW: viewportW,
            viewportH: viewportH,
            desktopW: desktopW,
            desktopH: desktopH,
            scaleMode: Self.toFfiScaleMode(scaleMode),
            zoom: zoom,
            panX: panX,
            panY: panY,
            bottomInsetH: bottomInsetH
        )
        return Self.mapViewportLayout(l)
    }

    func computePinchZoomPan(
        viewportW: Float,
        viewportH: Float,
        desktopW: UInt32,
        desktopH: UInt32,
        scaleMode: ViewportScaleModeModel,
        currentZoom: Float,
        currentPanX: Float,
        currentPanY: Float,
        targetZoom: Float,
        focusX: Float,
        focusY: Float,
        bottomInsetH: Float
    ) -> ViewportTransformModel {
        let t = ffiComputePinchZoomPan(
            viewportW: viewportW,
            viewportH: viewportH,
            desktopW: desktopW,
            desktopH: desktopH,
            scaleMode: Self.toFfiScaleMode(scaleMode),
            currentZoom: currentZoom,
            currentPanX: currentPanX,
            currentPanY: currentPanY,
            targetZoom: targetZoom,
            focusX: focusX,
            focusY: focusY,
            bottomInsetH: bottomInsetH
        )
        return ViewportTransformModel(zoom: t.zoom, panX: t.panX, panY: t.panY)
    }

    func viewportPointToDesktop(viewX: Float, viewY: Float, layout: ViewportLayoutModel) -> DesktopPointModel {
        let pt = ffiViewportPointToDesktop(
            viewX: viewX,
            viewY: viewY,
            layout: Self.toFfiViewportLayout(layout)
        )
        return DesktopPointModel(x: pt.x, y: pt.y, inBounds: pt.inBounds)
    }

    func computeKeyboardSafePan(
        viewportW: Float,
        viewportH: Float,
        keyboardInsetH: Float,
        toolbarH: Float,
        cursorDesktopX: Int32,
        cursorDesktopY: Int32,
        layout: ViewportLayoutModel
    ) -> ViewportTransformModel {
        let t = ffiComputeKeyboardSafePan(
            viewportW: viewportW,
            viewportH: viewportH,
            keyboardInsetH: keyboardInsetH,
            toolbarH: toolbarH,
            cursorDesktopX: cursorDesktopX,
            cursorDesktopY: cursorDesktopY,
            layout: Self.toFfiViewportLayout(layout)
        )
        return ViewportTransformModel(zoom: t.zoom, panX: t.panX, panY: t.panY)
    }

    func defaultMobileKeyDeck() -> [ShortcutButtonModel] {
        ffiDefaultMobileKeyDeck().map {
            ShortcutButtonModel(id: $0.id, label: $0.label, keys: $0.keys, detail: $0.description)
        }
    }

    func validateKeyDeckEntry(_ entry: ShortcutButtonModel) throws -> ShortcutButtonModel {
        do {
            let validated = try ffiValidateKeyDeckEntry(
                MobileShortcutButton(
                    id: entry.id,
                    label: entry.label,
                    keys: entry.keys,
                    description: entry.detail
                )
            )
            return ShortcutButtonModel(
                id: validated.id,
                label: validated.label,
                keys: validated.keys,
                detail: validated.description
            )
        } catch {
            throw mapMobileError(error)
        }
    }

    func resolveOsLocale(_ osTag: String) -> String {
        ffiResolveOsLocale(osTag)
    }

    func translate(localeBcp47: String, key: String) -> String? {
        try? ffiI18nT(localeBcp47, key)
    }

    func translateFormatted(localeBcp47: String, key: String, args: [(String, String)]) -> String? {
        let ffiArgs = args.map { MobileKeyValueArg(key: $0.0, value: $0.1) }
        return try? ffiI18nTFmt(localeBcp47, key, ffiArgs)
    }

    func connectSession(spec: HostConnectionSpec, observer: DesktopSessionObserverProtocol) throws -> DesktopSessionDriverProtocol {
        try UniFfiSessionDriver.connect(spec: spec, observer: observer)
    }

    func makeOpusDecoder() throws -> OpusDecoderDriverProtocol {
        do {
            return try UniFfiOpusDecoderDriver()
        } catch {
            throw mapMobileError(error)
        }
    }

    // MARK: - Type Converters

    static func mapProtocol(_ p: MobileProtocol) -> RemoteProtocol {
        switch p {
        case .native: return .native
        case .rdp: return .rdp
        case .vnc: return .vnc
        }
    }

    static func toFfiProtocol(_ p: RemoteProtocol) -> MobileProtocol {
        switch p {
        case .native: return .native
        case .rdp: return .rdp
        case .vnc: return .vnc
        }
    }

    static func mapTransportPref(_ m: MobileTransportMode) -> NativeTransportPreference {
        switch m {
        case .auto: return .auto
        case .quic: return .quic
        case .tcp: return .tcp
        }
    }

    static func toFfiTransportPref(_ m: NativeTransportPreference) -> MobileTransportMode {
        switch m {
        case .auto: return .auto
        case .quic: return .quic
        case .tcp: return .tcp
        }
    }

    static func mapRdpSecurity(_ s: MobileRdpSecurity) -> RdpSecurityMode {
        switch s {
        case .any: return .any
        case .nla: return .nla
        case .tls: return .tls
        case .rdp: return .rdp
        }
    }

    static func toFfiRdpSecurity(_ s: RdpSecurityMode) -> MobileRdpSecurity {
        switch s {
        case .any: return .any
        case .nla: return .nla
        case .tls: return .tls
        case .rdp: return .rdp
        }
    }

    static func mapTokenRole(_ r: MobileTokenRole) -> ScopedTokenRole {
        switch r {
        case .owner: return .owner
        case .supportGuest: return .supportGuest
        case .aiAgent: return .aiAgent
        case .viewOnly: return .viewOnly
        case .custom: return .custom
        }
    }

    static func mapActiveCodec(_ c: MobileActiveVideoCodec) -> ActiveVideoCodecModel {
        switch c {
        case .tiles: return .tiles
        case .h264: return .h264
        case .hevc: return .hevc
        }
    }

    static func toFfiActiveCodec(_ c: ActiveVideoCodecModel) -> MobileActiveVideoCodec {
        switch c {
        case .tiles: return .tiles
        case .h264: return .h264
        case .hevc: return .hevc
        }
    }

    static func mapCodecMode(_ m: MobileVideoCodecMode) -> VideoCodecModeModel {
        switch m {
        case .auto: return .auto
        case .tiles: return .tiles
        case .h264: return .h264
        case .hevc: return .hevc
        }
    }

    static func toFfiCodecMode(_ m: VideoCodecModeModel) -> MobileVideoCodecMode {
        switch m {
        case .auto: return .auto
        case .tiles: return .tiles
        case .h264: return .h264
        case .hevc: return .hevc
        }
    }

    static func toFfiScaleMode(_ m: ViewportScaleModeModel) -> MobileViewportScaleMode {
        switch m {
        case .fit: return .fit
        case .fill: return .fill
        case .oneToOne: return .oneToOne
        }
    }

    static func mapScaleMode(_ m: MobileViewportScaleMode) -> ViewportScaleModeModel {
        switch m {
        case .fit: return .fit
        case .fill: return .fill
        case .oneToOne: return .oneToOne
        }
    }

    static func mapViewportLayout(_ l: MobileViewportLayout) -> ViewportLayoutModel {
        ViewportLayoutModel(
            viewportW: l.viewportW,
            viewportH: l.viewportH,
            desktopW: l.desktopW,
            desktopH: l.desktopH,
            scaleMode: mapScaleMode(l.scaleMode),
            baseScale: l.baseScale,
            zoom: l.zoom,
            effectiveScale: l.effectiveScale,
            renderedW: l.renderedW,
            renderedH: l.renderedH,
            offsetX: l.offsetX,
            offsetY: l.offsetY,
            panX: l.panX,
            panY: l.panY,
            bottomInsetH: l.bottomInsetH
        )
    }

    static func toFfiViewportLayout(_ l: ViewportLayoutModel) -> MobileViewportLayout {
        MobileViewportLayout(
            viewportW: l.viewportW,
            viewportH: l.viewportH,
            desktopW: l.desktopW,
            desktopH: l.desktopH,
            scaleMode: toFfiScaleMode(l.scaleMode),
            baseScale: l.baseScale,
            zoom: l.zoom,
            effectiveScale: l.effectiveScale,
            renderedW: l.renderedW,
            renderedH: l.renderedH,
            offsetX: l.offsetX,
            offsetY: l.offsetY,
            panX: l.panX,
            panY: l.panY,
            bottomInsetH: l.bottomInsetH
        )
    }
}

final class UniFfiOpusDecoderDriver: OpusDecoderDriverProtocol, @unchecked Sendable {
    private let decoder: MobileOpusDecoder

    init() throws {
        self.decoder = try MobileOpusDecoder()
    }

    func decodeFrame(opusPayload: Data) throws -> [Float] {
        do {
            return try decoder.decodeFrame(opusPayload: opusPayload)
        } catch {
            throw mapMobileError(error)
        }
    }

    func decodePlc() throws -> [Float] {
        do {
            return try decoder.decodePlc()
        } catch {
            throw mapMobileError(error)
        }
    }

    func reset() throws {
        do {
            try decoder.reset()
        } catch {
            throw mapMobileError(error)
        }
    }

    var sampleRate: UInt32 { decoder.sampleRate() }
    var channels: UInt8 { decoder.channels() }
}
