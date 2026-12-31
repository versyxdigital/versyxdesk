import Foundation

/// Exact mouse button bitmask verified against `crates/versyxdesk-host/src/input.rs`
/// (standard RFB/Native v2 convention: L=0x01, M=0x02, R=0x04; X1=0x08, X2=0x10 for relative mouse).
public struct MouseButtonMask: OptionSet, Hashable, Sendable {
    public let rawValue: UInt32
    public init(rawValue: UInt32) { self.rawValue = rawValue }

    public static let left   = MouseButtonMask(rawValue: 0x01)
    public static let middle = MouseButtonMask(rawValue: 0x02)
    public static let right  = MouseButtonMask(rawValue: 0x04)
    public static let x1     = MouseButtonMask(rawValue: 0x08)
    public static let x2     = MouseButtonMask(rawValue: 0x10)

    public var absoluteMask: UInt32 { rawValue & 0x07 }
    public var relativeMask: UInt8 { UInt8(rawValue & 0x1F) }
}

/// Exact Native v2 `0x3F TouchEvent` contact flags (`crates/versyxdesk-core/src/desktop/native_proto.rs`).
public struct TouchContactFlag: OptionSet, Hashable, Sendable {
    public let rawValue: UInt8
    public init(rawValue: UInt8) { self.rawValue = rawValue }

    public static let primary    = TouchContactFlag(rawValue: 0x01)
    public static let confidence = TouchContactFlag(rawValue: 0x02)
}

public enum TouchContactPhase: String, Equatable, Sendable {
    case down
    case move
    case up
    case cancel
}

public struct TouchContactModel: Equatable, Sendable {
    public static let maxContactsPerEvent = 10
    public static let maxPressure: UInt16 = 1024

    public var contactId: UInt32
    public var phase: TouchContactPhase
    public var flags: UInt8
    public var x: Int32
    public var y: Int32
    public var contactWidth: UInt16
    public var contactHeight: UInt16
    public var pressure: UInt16

    public init(
        contactId: UInt32,
        phase: TouchContactPhase,
        flags: UInt8,
        x: Int32,
        y: Int32,
        contactWidth: UInt16 = 12,
        contactHeight: UInt16 = 12,
        pressure: UInt16 = 512
    ) {
        self.contactId = contactId
        self.phase = phase
        self.flags = flags & 0x03
        self.x = x
        self.y = y
        self.contactWidth = contactWidth
        self.contactHeight = contactHeight
        self.pressure = min(pressure, Self.maxPressure)
    }
}

public enum ActiveTransportModel: String, Equatable, Sendable {
    case tcp
    case quic
    case sshTcp

    public var badge: String {
        switch self {
        case .tcp: return "TCP"
        case .quic: return "QUIC"
        case .sshTcp: return "SSH"
        }
    }

    public var detailLabel: String {
        switch self {
        case .tcp: return L10n.shared.tr(.sessionTransportTcp, fallback: "Encrypted · TCP")
        case .quic: return L10n.shared.tr(.sessionTransportQuic, fallback: "Encrypted · QUIC")
        case .sshTcp: return L10n.shared.tr(.sessionTransportSsh, fallback: "SSH Tunnel")
        }
    }
}

public enum VideoCodecModeModel: String, CaseIterable, Equatable, Sendable {
    case auto
    case tiles
    case h264
    case hevc

    public var label: String {
        switch self {
        case .auto: return L10n.shared.tr(.commonAutomatic, fallback: "Automatic")
        case .tiles: return L10n.shared.tr(.sessionCodecLosslessTiles, fallback: "Lossless Tiles")
        case .h264: return "H.264"
        case .hevc: return "HEVC"
        }
    }
}

public enum ActiveVideoCodecModel: String, Equatable, Sendable {
    case tiles
    case h264
    case hevc

    public var badge: String {
        switch self {
        case .tiles: return "LZ4"
        case .h264: return "H.264"
        case .hevc: return "HEVC"
        }
    }
}

public enum HdrToneMapModel: String, Equatable, Sendable {
    case aces
    case reinhard
}

public struct VideoCodecConfigModel: Equatable, Sendable {
    public var mode: VideoCodecModeModel
    public var maxBitrateKbps: UInt32
    public var losslessTextRefinement: Bool
    public var hdrToneMap: HdrToneMapModel
    public var minBitrateKbps: UInt32
    public var maxFps: UInt32
    public var keyframeIntervalSecs: UInt32
    public var lowBandwidthProfile: Bool

    public init(
        mode: VideoCodecModeModel = .auto,
        maxBitrateKbps: UInt32 = 0,
        losslessTextRefinement: Bool = true,
        hdrToneMap: HdrToneMapModel = .aces,
        minBitrateKbps: UInt32 = 0,
        maxFps: UInt32 = 0,
        keyframeIntervalSecs: UInt32 = 0,
        lowBandwidthProfile: Bool = false
    ) {
        self.mode = mode
        self.maxBitrateKbps = maxBitrateKbps
        self.losslessTextRefinement = losslessTextRefinement
        self.hdrToneMap = hdrToneMap
        self.minBitrateKbps = minBitrateKbps
        self.maxFps = maxFps
        self.keyframeIntervalSecs = keyframeIntervalSecs
        self.lowBandwidthProfile = lowBandwidthProfile
    }
}

public struct VideoCodecStatusModel: Equatable, Sendable {
    public var activeCodec: ActiveVideoCodecModel
    public var hardwareAccelerated: Bool
    public var encoderName: String?
    public var targetBitrateKbps: UInt32
    public var losslessTextRefinement: Bool
    public var h264Supported: Bool
    public var hevcSupported: Bool
    public var hdrActive: Bool
    public var lowBandwidthProfile: Bool
    public var effectiveFps: UInt32

    public init(
        activeCodec: ActiveVideoCodecModel = .tiles,
        hardwareAccelerated: Bool = false,
        encoderName: String? = nil,
        targetBitrateKbps: UInt32 = 0,
        losslessTextRefinement: Bool = true,
        h264Supported: Bool = false,
        hevcSupported: Bool = false,
        hdrActive: Bool = false,
        lowBandwidthProfile: Bool = false,
        effectiveFps: UInt32 = 60
    ) {
        self.activeCodec = activeCodec
        self.hardwareAccelerated = hardwareAccelerated
        self.encoderName = encoderName
        self.targetBitrateKbps = targetBitrateKbps
        self.losslessTextRefinement = losslessTextRefinement
        self.h264Supported = h264Supported
        self.hevcSupported = hevcSupported
        self.hdrActive = hdrActive
        self.lowBandwidthProfile = lowBandwidthProfile
        self.effectiveFps = effectiveFps
    }

    public var compactBadge: String {
        switch activeCodec {
        case .hevc: return hardwareAccelerated ? "HEVC HW" : "HEVC"
        case .h264: return hardwareAccelerated ? "H.264 HW" : "H.264"
        case .tiles: return "LZ4"
        }
    }
}

public struct MonitorInfoModel: Identifiable, Equatable, Sendable {
    public var id: UInt32 { index }
    public var index: UInt32
    public var name: String
    public var x: Int32
    public var y: Int32
    public var width: UInt32
    public var height: UInt32
    public var isPrimary: Bool
    public var isHdr: Bool

    public init(
        index: UInt32,
        name: String,
        x: Int32,
        y: Int32,
        width: UInt32,
        height: UInt32,
        isPrimary: Bool,
        isHdr: Bool
    ) {
        self.index = index
        self.name = name
        self.x = x
        self.y = y
        self.width = width
        self.height = height
        self.isPrimary = isPrimary
        self.isHdr = isHdr
    }
}

public enum SessionStateModel: Equatable, Sendable {
    case connecting
    case approvalPending(timeoutSecs: UInt32)
    case connected
    case reconnecting(attempt: UInt32, maxAttempts: UInt32, delayMs: UInt64, reason: String)
    case disconnected(reason: String?, recoverable: Bool)

    public var isConnected: Bool {
        if case .connected = self { return true }
        return false
    }
}

public struct SessionCapabilitiesModel: Equatable, Sendable {
    public var `protocol`: RemoteProtocol
    public var width: UInt32
    public var height: UInt32
    public var hostName: String
    public var hostVersion: String?
    public var monitors: [MonitorInfoModel]
    public var activeMonitor: UInt32
    public var activeTransport: ActiveTransportModel
    public var tokenRole: ScopedTokenRole?
    public var tokenLabel: String?
    public var tokenExpiresAt: String?
    public var inputAllowed: Bool
    public var clipboardAllowed: Bool
    public var filesAllowed: Bool
    public var audioSupported: Bool
    public var audioAllowed: Bool
    public var clipboardImageSupported: Bool
    public var cursorShapeSupported: Bool
    public var multiMonitorSupported: Bool
    public var fileTransferV2Supported: Bool
    public var maxChunkedFileBytes: UInt64
    public var powerActionsSupported: Bool
    public var powerActionsAllowed: Bool
    public var videoH264Supported: Bool
    public var videoHevcSupported: Bool
    public var relativeMouseSupported: Bool
    public var penInputSupported: Bool
    public var touchInputSupported: Bool
    public var gamepadSupported: Bool
    public var gamepadAllowed: Bool
    public var gamepadDriverAvailable: Bool
    public var mobileAbrSupported: Bool
    public var hostMacAddress: String?
    public var displayResizeSupported: Bool
    public var displayResizeAllowed: Bool
    public var privacyCurtainSupported: Bool
    public var privacyCurtainAllowed: Bool
    public var privacyCurtainActive: Bool
    public var privacyCurtainLocalInputLocked: Bool
    public var annotationsSupported: Bool
    public var annotationsAllowed: Bool
    public var supportChatSupported: Bool
    public var supportChatAllowed: Bool
    public var remoteShellSupported: Bool
    public var remoteShellAllowed: Bool
    public var fileBrowserSupported: Bool
    public var fileBrowserAllowed: Bool

    public init(
        protocol: RemoteProtocol = .native,
        width: UInt32 = 1920,
        height: UInt32 = 1080,
        hostName: String = "",
        hostVersion: String? = nil,
        monitors: [MonitorInfoModel] = [],
        activeMonitor: UInt32 = 0,
        activeTransport: ActiveTransportModel = .tcp,
        tokenRole: ScopedTokenRole? = nil,
        tokenLabel: String? = nil,
        tokenExpiresAt: String? = nil,
        inputAllowed: Bool = true,
        clipboardAllowed: Bool = true,
        filesAllowed: Bool = false,
        audioSupported: Bool = false,
        audioAllowed: Bool = false,
        clipboardImageSupported: Bool = false,
        cursorShapeSupported: Bool = false,
        multiMonitorSupported: Bool = false,
        fileTransferV2Supported: Bool = false,
        maxChunkedFileBytes: UInt64 = 0,
        powerActionsSupported: Bool = false,
        powerActionsAllowed: Bool = false,
        videoH264Supported: Bool = false,
        videoHevcSupported: Bool = false,
        relativeMouseSupported: Bool = false,
        penInputSupported: Bool = false,
        touchInputSupported: Bool = false,
        gamepadSupported: Bool = false,
        gamepadAllowed: Bool = false,
        gamepadDriverAvailable: Bool = false,
        mobileAbrSupported: Bool = false,
        hostMacAddress: String? = nil,
        displayResizeSupported: Bool = false,
        displayResizeAllowed: Bool = false,
        privacyCurtainSupported: Bool = false,
        privacyCurtainAllowed: Bool = false,
        privacyCurtainActive: Bool = false,
        privacyCurtainLocalInputLocked: Bool = false,
        annotationsSupported: Bool = false,
        annotationsAllowed: Bool = false,
        supportChatSupported: Bool = false,
        supportChatAllowed: Bool = false,
        remoteShellSupported: Bool = false,
        remoteShellAllowed: Bool = false,
        fileBrowserSupported: Bool = false,
        fileBrowserAllowed: Bool = false
    ) {
        self.`protocol` = `protocol`
        self.width = width
        self.height = height
        self.hostName = hostName
        self.hostVersion = hostVersion
        self.monitors = monitors
        self.activeMonitor = activeMonitor
        self.activeTransport = activeTransport
        self.tokenRole = tokenRole
        self.tokenLabel = tokenLabel
        self.tokenExpiresAt = tokenExpiresAt
        self.inputAllowed = inputAllowed
        self.clipboardAllowed = clipboardAllowed
        self.filesAllowed = filesAllowed
        self.audioSupported = audioSupported
        self.audioAllowed = audioAllowed
        self.clipboardImageSupported = clipboardImageSupported
        self.cursorShapeSupported = cursorShapeSupported
        self.multiMonitorSupported = multiMonitorSupported
        self.fileTransferV2Supported = fileTransferV2Supported
        self.maxChunkedFileBytes = maxChunkedFileBytes
        self.powerActionsSupported = powerActionsSupported
        self.powerActionsAllowed = powerActionsAllowed
        self.videoH264Supported = videoH264Supported
        self.videoHevcSupported = videoHevcSupported
        self.relativeMouseSupported = relativeMouseSupported
        self.penInputSupported = penInputSupported
        self.touchInputSupported = touchInputSupported
        self.gamepadSupported = gamepadSupported
        self.gamepadAllowed = gamepadAllowed
        self.gamepadDriverAvailable = gamepadDriverAvailable
        self.mobileAbrSupported = mobileAbrSupported
        self.hostMacAddress = hostMacAddress
        self.displayResizeSupported = displayResizeSupported
        self.displayResizeAllowed = displayResizeAllowed
        self.privacyCurtainSupported = privacyCurtainSupported
        self.privacyCurtainAllowed = privacyCurtainAllowed
        self.privacyCurtainActive = privacyCurtainActive
        self.privacyCurtainLocalInputLocked = privacyCurtainLocalInputLocked
        self.annotationsSupported = annotationsSupported
        self.annotationsAllowed = annotationsAllowed
        self.supportChatSupported = supportChatSupported
        self.supportChatAllowed = supportChatAllowed
        self.remoteShellSupported = remoteShellSupported
        self.remoteShellAllowed = remoteShellAllowed
        self.fileBrowserSupported = fileBrowserSupported
        self.fileBrowserAllowed = fileBrowserAllowed
    }

    public var isViewOnly: Bool {
        !inputAllowed || tokenRole == .viewOnly
    }

    public var isOwnerScope: Bool {
        // Direct RDP/VNC have no scoped token role; Native v2 enforces Owner explicitly.
        guard `protocol` == .native else { return true }
        return tokenRole == nil || tokenRole == .owner
    }
}

public struct SessionTelemetryModel: Equatable, Sendable {
    public var rttMs: UInt32?
    public var fps: Float
    public var rxBytesPerSec: UInt64
    public var audioBytesPerSec: UInt64
    public var hostCpuPercent: Float?
    public var hostRamUsedMb: UInt64?
    public var hostRamTotalMb: UInt64?
    public var hostRamPercent: Float?
    public var quicLostPackets: UInt64?
    public var quicCwndBytes: UInt64?

    public init(
        rttMs: UInt32? = nil,
        fps: Float = 0,
        rxBytesPerSec: UInt64 = 0,
        audioBytesPerSec: UInt64 = 0,
        hostCpuPercent: Float? = nil,
        hostRamUsedMb: UInt64? = nil,
        hostRamTotalMb: UInt64? = nil,
        hostRamPercent: Float? = nil,
        quicLostPackets: UInt64? = nil,
        quicCwndBytes: UInt64? = nil
    ) {
        self.rttMs = rttMs
        self.fps = fps
        self.rxBytesPerSec = rxBytesPerSec
        self.audioBytesPerSec = audioBytesPerSec
        self.hostCpuPercent = hostCpuPercent
        self.hostRamUsedMb = hostRamUsedMb
        self.hostRamTotalMb = hostRamTotalMb
        self.hostRamPercent = hostRamPercent
        self.quicLostPackets = quicLostPackets
        self.quicCwndBytes = quicCwndBytes
    }

    public var formattedBitrate: String {
        let kbps = Double(rxBytesPerSec) * 8.0 / 1000.0
        if kbps >= 1000.0 {
            return String(format: "%.1f Mbps", kbps / 1000.0)
        }
        return String(format: "%.0f kbps", kbps)
    }
}

public struct VideoFrameModel: Sendable {
    public var monitorIndex: UInt32
    public var codec: ActiveVideoCodecModel
    public var width: UInt32
    public var height: UInt32
    public var seq: UInt64
    public var isKeyframe: Bool
    public var bitrateKbps: UInt32
    public var annexB: Data

    public init(
        monitorIndex: UInt32,
        codec: ActiveVideoCodecModel,
        width: UInt32,
        height: UInt32,
        seq: UInt64,
        isKeyframe: Bool,
        bitrateKbps: UInt32,
        annexB: Data
    ) {
        self.monitorIndex = monitorIndex
        self.codec = codec
        self.width = width
        self.height = height
        self.seq = seq
        self.isKeyframe = isKeyframe
        self.bitrateKbps = bitrateKbps
        self.annexB = annexB
    }
}

public struct ParsedAccessUnitModel: Equatable, Sendable {
    public var codec: ActiveVideoCodecModel
    public var vps: [Data]
    public var sps: [Data]
    public var pps: [Data]
    public var avccSampleData: Data
    public var isIdr: Bool
    public var hasParameterSets: Bool
    public var vclNalCount: UInt32
    public var totalNalCount: UInt32

    public init(
        codec: ActiveVideoCodecModel,
        vps: [Data],
        sps: [Data],
        pps: [Data],
        avccSampleData: Data,
        isIdr: Bool,
        hasParameterSets: Bool,
        vclNalCount: UInt32,
        totalNalCount: UInt32
    ) {
        self.codec = codec
        self.vps = vps
        self.sps = sps
        self.pps = pps
        self.avccSampleData = avccSampleData
        self.isIdr = isIdr
        self.hasParameterSets = hasParameterSets
        self.vclNalCount = vclNalCount
        self.totalNalCount = totalNalCount
    }
}

public struct MoveRectModel: Equatable, Sendable {
    public var srcX: Int32
    public var srcY: Int32
    public var dstX: Int32
    public var dstY: Int32
    public var width: UInt32
    public var height: UInt32

    public init(srcX: Int32, srcY: Int32, dstX: Int32, dstY: Int32, width: UInt32, height: UInt32) {
        self.srcX = srcX
        self.srcY = srcY
        self.dstX = dstX
        self.dstY = dstY
        self.width = width
        self.height = height
    }
}

public struct TilePatchModel: Sendable {
    public var x: UInt32
    public var y: UInt32
    public var width: UInt32
    public var height: UInt32
    public var rgba: Data

    public init(x: UInt32, y: UInt32, width: UInt32, height: UInt32, rgba: Data) {
        self.x = x
        self.y = y
        self.width = width
        self.height = height
        self.rgba = rgba
    }
}

public struct TileOverlayModel: Sendable {
    public var monitorIndex: UInt32
    public var frameWidth: UInt32
    public var frameHeight: UInt32
    public var seq: UInt64
    public var isFullFrame: Bool
    public var moves: [MoveRectModel]
    public var tiles: [TilePatchModel]

    public init(
        monitorIndex: UInt32,
        frameWidth: UInt32,
        frameHeight: UInt32,
        seq: UInt64,
        isFullFrame: Bool,
        moves: [MoveRectModel],
        tiles: [TilePatchModel]
    ) {
        self.monitorIndex = monitorIndex
        self.frameWidth = frameWidth
        self.frameHeight = frameHeight
        self.seq = seq
        self.isFullFrame = isFullFrame
        self.moves = moves
        self.tiles = tiles
    }
}

public struct RgbaFrameModel: Sendable {
    public var monitorIndex: UInt32
    public var width: UInt32
    public var height: UInt32
    public var seq: UInt64
    public var rgba: Data

    public init(monitorIndex: UInt32, width: UInt32, height: UInt32, seq: UInt64, rgba: Data) {
        self.monitorIndex = monitorIndex
        self.width = width
        self.height = height
        self.seq = seq
        self.rgba = rgba
    }
}

public struct CursorShapeModel: Equatable, Sendable {
    public var shapeId: UInt64
    public var visible: Bool
    public var standardKind: String
    public var width: UInt16
    public var height: UInt16
    public var hotspotX: UInt16
    public var hotspotY: UInt16
    public var rgba: Data?

    public init(
        shapeId: UInt64,
        visible: Bool,
        standardKind: String,
        width: UInt16,
        height: UInt16,
        hotspotX: UInt16,
        hotspotY: UInt16,
        rgba: Data?
    ) {
        self.shapeId = shapeId
        self.visible = visible
        self.standardKind = standardKind
        self.width = width
        self.height = height
        self.hotspotX = hotspotX
        self.hotspotY = hotspotY
        self.rgba = rgba
    }
}

public enum AudioPacketModel: Sendable {
    case opus(seq: UInt32, payload: Data)
    case pcmStereo48k(seq: UInt32, samples: [Float])
}

public struct AudioStatusModel: Equatable, Sendable {
    public var supported: Bool
    public var allowed: Bool
    public var active: Bool
    public var message: String?

    public init(supported: Bool, allowed: Bool, active: Bool, message: String? = nil) {
        self.supported = supported
        self.allowed = allowed
        self.active = active
        self.message = message
    }
}

public enum ViewportScaleModeModel: String, CaseIterable, Codable, Equatable, Sendable {
    case fit
    case fill
    case oneToOne

    public var label: String {
        switch self {
        case .fit: return L10n.shared.tr(.sessionScaleFit, fallback: "Fit")
        case .fill: return L10n.shared.tr(.sessionScaleFill, fallback: "Fill")
        case .oneToOne: return "1:1"
        }
    }
}

public struct ViewportLayoutModel: Equatable, Sendable {
    public var viewportW: Float
    public var viewportH: Float
    public var desktopW: UInt32
    public var desktopH: UInt32
    public var scaleMode: ViewportScaleModeModel
    public var baseScale: Float
    public var zoom: Float
    public var effectiveScale: Float
    public var renderedW: Float
    public var renderedH: Float
    public var offsetX: Float
    public var offsetY: Float
    public var panX: Float
    public var panY: Float
    public var bottomInsetH: Float

    public init(
        viewportW: Float,
        viewportH: Float,
        desktopW: UInt32,
        desktopH: UInt32,
        scaleMode: ViewportScaleModeModel,
        baseScale: Float,
        zoom: Float,
        effectiveScale: Float,
        renderedW: Float,
        renderedH: Float,
        offsetX: Float,
        offsetY: Float,
        panX: Float,
        panY: Float,
        bottomInsetH: Float
    ) {
        self.viewportW = viewportW
        self.viewportH = viewportH
        self.desktopW = desktopW
        self.desktopH = desktopH
        self.scaleMode = scaleMode
        self.baseScale = baseScale
        self.zoom = zoom
        self.effectiveScale = effectiveScale
        self.renderedW = renderedW
        self.renderedH = renderedH
        self.offsetX = offsetX
        self.offsetY = offsetY
        self.panX = panX
        self.panY = panY
        self.bottomInsetH = bottomInsetH
    }
}

public struct DesktopPointModel: Equatable, Sendable {
    public var x: Int32
    public var y: Int32
    public var inBounds: Bool

    public init(x: Int32, y: Int32, inBounds: Bool) {
        self.x = x
        self.y = y
        self.inBounds = inBounds
    }
}

public struct ViewportTransformModel: Equatable, Sendable {
    public var zoom: Float
    public var panX: Float
    public var panY: Float

    public init(zoom: Float, panX: Float, panY: Float) {
        self.zoom = zoom
        self.panX = panX
        self.panY = panY
    }
}

public enum HostReachabilityStateModel: String, Equatable, Sendable {
    case unknown
    case online
    case sleeping
    case offline
}

public struct ReachabilityTargetModel: Equatable, Sendable {
    public var hostId: String
    public var hostname: String
    public var port: UInt16
    public var hasWolMac: Bool
    public var sshJumpHost: String?
    public var sshJumpPort: UInt16?

    public init(
        hostId: String,
        hostname: String,
        port: UInt16,
        hasWolMac: Bool,
        sshJumpHost: String? = nil,
        sshJumpPort: UInt16? = nil
    ) {
        self.hostId = hostId
        self.hostname = hostname
        self.port = port
        self.hasWolMac = hasWolMac
        self.sshJumpHost = sshJumpHost
        self.sshJumpPort = sshJumpPort
    }
}

public struct HostReachabilityModel: Equatable, Sendable {
    public var hostId: String
    public var state: HostReachabilityStateModel
    public var latencyMs: UInt32?
    public var checkedAtMs: Int64

    public init(
        hostId: String,
        state: HostReachabilityStateModel,
        latencyMs: UInt32? = nil,
        checkedAtMs: Int64 = 0
    ) {
        self.hostId = hostId
        self.state = state
        self.latencyMs = latencyMs
        self.checkedAtMs = checkedAtMs
    }
}

public enum DiscoverySourceModel: String, Equatable, Sendable {
    case lan
    case tailscale
}

public struct DiscoveredHostModel: Identifiable, Hashable, Sendable {
    public var id: String { "\(ip):\(port):\(name)" }
    public var source: DiscoverySourceModel
    public var name: String
    public var hostname: String
    public var ip: String
    public var port: UInt16
    public var hostVersion: String?
    public var certFpPrefix: String?
    public var quicEnabled: Bool
    public var online: Bool
    public var hostReady: Bool

    public init(
        source: DiscoverySourceModel,
        name: String,
        hostname: String,
        ip: String,
        port: UInt16,
        hostVersion: String? = nil,
        certFpPrefix: String? = nil,
        quicEnabled: Bool = true,
        online: Bool = true,
        hostReady: Bool = true
    ) {
        self.source = source
        self.name = name
        self.hostname = hostname
        self.ip = ip
        self.port = port
        self.hostVersion = hostVersion
        self.certFpPrefix = certFpPrefix
        self.quicEnabled = quicEnabled
        self.online = online
        self.hostReady = hostReady
    }
}

public struct SshHostKeyProbeModel: Equatable, Sendable {
    public var jumpHost: String
    public var jumpPort: UInt16
    public var algorithm: String
    public var fingerprintSha256: String

    public init(jumpHost: String, jumpPort: UInt16, algorithm: String, fingerprintSha256: String) {
        self.jumpHost = jumpHost
        self.jumpPort = jumpPort
        self.algorithm = algorithm
        self.fingerprintSha256 = fingerprintSha256
    }
}

public struct WolDispatchResult: Equatable, Sendable {
    public var macAddress: String
    public var broadcastTargets: [String]

    public init(macAddress: String, broadcastTargets: [String]) {
        self.macAddress = macAddress
        self.broadcastTargets = broadcastTargets
    }
}

// MARK: - Milestone 27 Peripheral, Power-User & Localization Models

public struct GamepadReportModel: Equatable, Sendable {
    public static let validButtonsMask: UInt16 = 0xF7FF

    public var slot: UInt8
    public var connected: Bool
    public var buttons: UInt16
    public var leftTrigger: UInt8
    public var rightTrigger: UInt8
    public var thumbLx: Int16
    public var thumbLy: Int16
    public var thumbRx: Int16
    public var thumbRy: Int16
    public var seq: UInt16

    public init(
        slot: UInt8,
        connected: Bool,
        buttons: UInt16 = 0,
        leftTrigger: UInt8 = 0,
        rightTrigger: UInt8 = 0,
        thumbLx: Int16 = 0,
        thumbLy: Int16 = 0,
        thumbRx: Int16 = 0,
        thumbRy: Int16 = 0,
        seq: UInt16 = 0
    ) {
        self.slot = min(slot, 3)
        self.connected = connected
        self.buttons = buttons & Self.validButtonsMask
        self.leftTrigger = leftTrigger
        self.rightTrigger = rightTrigger
        self.thumbLx = thumbLx
        self.thumbLy = thumbLy
        self.thumbRx = thumbRx
        self.thumbRy = thumbRy
        self.seq = seq
    }

    public static func neutral(slot: UInt8, connected: Bool, seq: UInt16) -> GamepadReportModel {
        GamepadReportModel(slot: slot, connected: connected, seq: seq)
    }
}

public enum GamepadStatusKindModel: String, Equatable, Sendable {
    case policy
    case slotState
    case rumble
    case error
}

public enum GamepadDriverStateModel: String, Equatable, Sendable {
    case notInstalled
    case ready
    case error
}

public struct GamepadStatusModel: Equatable, Sendable {
    public var kind: GamepadStatusKindModel
    public var allowed: Bool
    public var driverState: GamepadDriverStateModel
    public var slot: UInt8?
    public var connected: Bool
    public var activeSlotsMask: UInt8
    public var ledNumber: UInt8?
    public var largeMotor: UInt8
    public var smallMotor: UInt8
    public var errorCode: String?
    public var message: String?

    public init(
        kind: GamepadStatusKindModel,
        allowed: Bool,
        driverState: GamepadDriverStateModel,
        slot: UInt8? = nil,
        connected: Bool = false,
        activeSlotsMask: UInt8 = 0,
        ledNumber: UInt8? = nil,
        largeMotor: UInt8 = 0,
        smallMotor: UInt8 = 0,
        errorCode: String? = nil,
        message: String? = nil
    ) {
        self.kind = kind
        self.allowed = allowed
        self.driverState = driverState
        self.slot = slot
        self.connected = connected
        self.activeSlotsMask = activeSlotsMask
        self.ledNumber = ledNumber
        self.largeMotor = largeMotor
        self.smallMotor = smallMotor
        self.errorCode = errorCode
        self.message = message
    }
}

public enum PenPhaseModel: String, Equatable, Sendable {
    case hoverEnter
    case hoverMove
    case down
    case move
    case up
    case hoverLeave
    case cancel
}

public struct PenEventModel: Equatable, Sendable {
    public static let flagBarrel: UInt8 = 0x01
    public static let flagInverted: UInt8 = 0x02
    public static let flagEraser: UInt8 = 0x04

    public var monitorIndex: UInt32
    public var x: Int32
    public var y: Int32
    public var phase: PenPhaseModel
    public var penFlags: UInt8
    public var pressure: UInt16
    public var tiltX: Int8
    public var tiltY: Int8
    public var rotation: UInt16

    public init(
        monitorIndex: UInt32,
        x: Int32,
        y: Int32,
        phase: PenPhaseModel,
        penFlags: UInt8 = 0,
        pressure: UInt16 = 0,
        tiltX: Int8 = 0,
        tiltY: Int8 = 0,
        rotation: UInt16 = 0
    ) {
        self.monitorIndex = monitorIndex
        self.x = x
        self.y = y
        self.phase = phase
        self.penFlags = penFlags & 0x07
        self.pressure = min(pressure, 1024)
        self.tiltX = max(-90, min(90, tiltX))
        self.tiltY = max(-90, min(90, tiltY))
        self.rotation = rotation % 360
    }
}

public struct AnnotationPointModel: Equatable, Sendable {
    public var x: Int32
    public var y: Int32

    public init(x: Int32, y: Int32) {
        self.x = x
        self.y = y
    }
}

public struct AnnotationStatusModel: Equatable, Sendable {
    public var allowed: Bool
    public var active: Bool
    public var capturedInVideo: Bool
    public var message: String?
    public var error: String?

    public init(allowed: Bool, active: Bool, capturedInVideo: Bool, message: String? = nil, error: String? = nil) {
        self.allowed = allowed
        self.active = active
        self.capturedInVideo = capturedInVideo
        self.message = message
        self.error = error
    }
}

public struct PrivacyCurtainStatusModel: Equatable, Sendable {
    public var allowed: Bool
    public var active: Bool
    public var localInputLocked: Bool
    public var message: String?
    public var error: String?

    public init(allowed: Bool, active: Bool, localInputLocked: Bool, message: String? = nil, error: String? = nil) {
        self.allowed = allowed
        self.active = active
        self.localInputLocked = localInputLocked
        self.message = message
        self.error = error
    }
}

public struct SupportChatMessageModel: Identifiable, Equatable, Sendable {
    public var id: UInt64
    public var sender: String
    public var senderName: String
    public var text: String
    public var timestampMs: Int64
    public var clientMsgId: String?

    public init(id: UInt64, sender: String, senderName: String, text: String, timestampMs: Int64, clientMsgId: String? = nil) {
        self.id = id
        self.sender = sender
        self.senderName = senderName
        self.text = text
        self.timestampMs = timestampMs
        self.clientMsgId = clientMsgId
    }
}

public struct DisplayModeEntryModel: Identifiable, Hashable, Sendable {
    public var id: String { "\(width)x\(height)@\(refreshHz)" }
    public var width: UInt32
    public var height: UInt32
    public var refreshHz: UInt32

    public init(width: UInt32, height: UInt32, refreshHz: UInt32) {
        self.width = width
        self.height = height
        self.refreshHz = refreshHz
    }

    public var label: String {
        "\(width)×\(height) · \(refreshHz) Hz"
    }
}

public struct DisplayModeResponseModel: Equatable, Sendable {
    public var ok: Bool
    public var monitorIndex: UInt32
    public var currentMode: DisplayModeEntryModel?
    public var currentDpiScalePct: UInt32?
    public var supportedModes: [DisplayModeEntryModel]
    public var modified: Bool
    public var awaitingConfirm: Bool
    public var error: String?

    public init(
        ok: Bool,
        monitorIndex: UInt32,
        currentMode: DisplayModeEntryModel? = nil,
        currentDpiScalePct: UInt32? = nil,
        supportedModes: [DisplayModeEntryModel] = [],
        modified: Bool = false,
        awaitingConfirm: Bool = false,
        error: String? = nil
    ) {
        self.ok = ok
        self.monitorIndex = monitorIndex
        self.currentMode = currentMode
        self.currentDpiScalePct = currentDpiScalePct
        self.supportedModes = supportedModes
        self.modified = modified
        self.awaitingConfirm = awaitingConfirm
        self.error = error
    }
}

public enum PowerActionKindModel: String, CaseIterable, Equatable, Sendable {
    case lock
    case sleep
    case restart

    public var label: String {
        switch self {
        case .lock: return L10n.shared.tr(.sessionPowerLock, fallback: "Lock")
        case .sleep: return L10n.shared.tr(.sessionPowerSleep, fallback: "Sleep")
        case .restart: return L10n.shared.common(.restart, fallback: "Restart")
        }
    }

    public var displayName: String { label }
}

public struct PowerActionResultModel: Equatable, Sendable {
    public var ok: Bool
    public var action: PowerActionKindModel
    public var message: String
    public var error: String?

    public init(ok: Bool, action: PowerActionKindModel, message: String, error: String? = nil) {
        self.ok = ok
        self.action = action
        self.message = message
        self.error = error
    }
}

public enum RemoteShellKindModel: String, CaseIterable, Equatable, Sendable {
    case powerShell
    case windowsPowerShell
    case cmd

    public var label: String {
        switch self {
        case .powerShell: return "PowerShell 7"
        case .windowsPowerShell: return "Windows PowerShell"
        case .cmd: return "Command Prompt"
        }
    }

    public var displayName: String { label }
}

public enum ShellEventModel: Equatable, Sendable {
    case opened(shellId: UInt32, shellKind: RemoteShellKindModel, shellLabel: String, cwd: String?)
    case output(shellId: UInt32, data: Data)
    case exited(shellId: UInt32, exitCode: Int32?, reason: String?)
    case policyChanged(allowed: Bool, message: String?)
    case error(shellId: UInt32, message: String)
    case sessionDisconnected(reason: String)
}

public struct TerminalStyleRunModel: Equatable, Sendable {
    public var startByte: UInt32
    public var endByte: UInt32
    public var fgRgb: UInt32
    public var bgRgb: UInt32?
    public var bold: Bool
    public var dim: Bool
    public var italic: Bool
    public var underline: Bool

    public init(
        startByte: UInt32,
        endByte: UInt32,
        fgRgb: UInt32,
        bgRgb: UInt32?,
        bold: Bool,
        dim: Bool,
        italic: Bool,
        underline: Bool
    ) {
        self.startByte = startByte
        self.endByte = endByte
        self.fgRgb = fgRgb
        self.bgRgb = bgRgb
        self.bold = bold
        self.dim = dim
        self.italic = italic
        self.underline = underline
    }
}

public struct TerminalRowModel: Equatable, Sendable {
    public var text: String
    public var runs: [TerminalStyleRunModel]

    public init(text: String, runs: [TerminalStyleRunModel] = []) {
        self.text = text
        self.runs = runs
    }
}

public struct TerminalSnapshotModel: Equatable, Sendable {
    public var cols: UInt16
    public var rows: UInt16
    public var title: String?
    public var cursorVisible: Bool
    public var cursorRow: UInt32?
    public var cursorCol: UInt32?
    public var altScreenActive: Bool
    public var scrollbackLen: UInt32
    public var totalLines: UInt32
    public var visibleRows: [TerminalRowModel]

    public init(
        cols: UInt16 = 80,
        rows: UInt16 = 24,
        title: String? = nil,
        cursorVisible: Bool = true,
        cursorRow: UInt32? = nil,
        cursorCol: UInt32? = nil,
        altScreenActive: Bool = false,
        scrollbackLen: UInt32 = 0,
        totalLines: UInt32 = 0,
        visibleRows: [TerminalRowModel] = []
    ) {
        self.cols = cols
        self.rows = rows
        self.title = title
        self.cursorVisible = cursorVisible
        self.cursorRow = cursorRow
        self.cursorCol = cursorCol
        self.altScreenActive = altScreenActive
        self.scrollbackLen = scrollbackLen
        self.totalLines = totalLines
        self.visibleRows = visibleRows
    }
}

public struct FileBrowserRootModel: Identifiable, Hashable, Sendable {
    public var id: String { path }
    public var label: String
    public var path: String

    public init(label: String, path: String) {
        self.label = label
        self.path = path
    }
}

public struct FileBrowserEntryModel: Identifiable, Hashable, Sendable {
    public var id: String { "\(isDir ? "d" : "f"):\(name)" }
    public var name: String
    public var isDir: Bool
    public var size: UInt64
    public var modifiedMs: Int64
    public var readonly: Bool

    public init(name: String, isDir: Bool, size: UInt64, modifiedMs: Int64, readonly: Bool) {
        self.name = name
        self.isDir = isDir
        self.size = size
        self.modifiedMs = modifiedMs
        self.readonly = readonly
    }
}

public struct WalkFileEntryModel: Equatable, Sendable {
    public var relativePath: String
    public var size: UInt64
    public var modifiedMs: Int64

    public init(relativePath: String, size: UInt64, modifiedMs: Int64) {
        self.relativePath = relativePath
        self.size = size
        self.modifiedMs = modifiedMs
    }
}

public struct FileBrowserResponseModel: Equatable, Sendable {
    public var ok: Bool
    public var allowed: Bool
    public var roots: [FileBrowserRootModel]
    public var currentPath: String?
    public var parentPath: String?
    public var entries: [FileBrowserEntryModel]
    public var walkFiles: [WalkFileEntryModel]
    public var walkEmptyDirs: [String]
    public var nextCursor: UInt32?
    public var truncated: Bool
    public var message: String?
    public var error: String?

    public init(
        ok: Bool,
        allowed: Bool,
        roots: [FileBrowserRootModel] = [],
        currentPath: String? = nil,
        parentPath: String? = nil,
        entries: [FileBrowserEntryModel] = [],
        walkFiles: [WalkFileEntryModel] = [],
        walkEmptyDirs: [String] = [],
        nextCursor: UInt32? = nil,
        truncated: Bool = false,
        message: String? = nil,
        error: String? = nil
    ) {
        self.ok = ok
        self.allowed = allowed
        self.roots = roots
        self.currentPath = currentPath
        self.parentPath = parentPath
        self.entries = entries
        self.walkFiles = walkFiles
        self.walkEmptyDirs = walkEmptyDirs
        self.nextCursor = nextCursor
        self.truncated = truncated
        self.message = message
        self.error = error
    }
}

public struct FileTransferAckModel: Equatable, Sendable {
    public var filename: String
    public var ok: Bool
    public var savedPath: String?
    public var error: String?

    public init(filename: String, ok: Bool, savedPath: String? = nil, error: String? = nil) {
        self.filename = filename
        self.ok = ok
        self.savedPath = savedPath
        self.error = error
    }
}

public struct ChunkedTransferResultModel: Equatable, Sendable {
    public var transferId: UInt64
    public var bytesTransferred: UInt64
    public var totalBytes: UInt64
    public var savedPath: String?
    public var sha256Hex: String?
    public var resumedFromBytes: UInt64

    public init(
        transferId: UInt64,
        bytesTransferred: UInt64,
        totalBytes: UInt64,
        savedPath: String? = nil,
        sha256Hex: String? = nil,
        resumedFromBytes: UInt64 = 0
    ) {
        self.transferId = transferId
        self.bytesTransferred = bytesTransferred
        self.totalBytes = totalBytes
        self.savedPath = savedPath
        self.sha256Hex = sha256Hex
        self.resumedFromBytes = resumedFromBytes
    }
}

public struct LocaleInfoModel: Identifiable, Hashable, Sendable {
    public var id: String { bcp47 }
    public var bcp47: String
    public var nativeName: String
    public var englishName: String
    public var localizedName: String
    public var pickerLabel: String

    public init(bcp47: String, nativeName: String, englishName: String, localizedName: String, pickerLabel: String) {
        self.bcp47 = bcp47
        self.nativeName = nativeName
        self.englishName = englishName
        self.localizedName = localizedName
        self.pickerLabel = pickerLabel
    }
}
