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
        case .tcp: return "TLS 1.3 · TCP"
        case .quic: return "TLS 1.3 · QUIC (UDP)"
        case .sshTcp: return "SSH Tunnel · TCP"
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
        case .auto: return "Auto"
        case .tiles: return "Tiles (LZ4)"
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
    public var cursorShapeSupported: Bool
    public var multiMonitorSupported: Bool
    public var videoH264Supported: Bool
    public var videoHevcSupported: Bool
    public var relativeMouseSupported: Bool
    public var touchInputSupported: Bool
    public var mobileAbrSupported: Bool
    public var hostMacAddress: String?
    public var privacyCurtainSupported: Bool
    public var privacyCurtainActive: Bool
    public var remoteShellSupported: Bool
    public var fileBrowserSupported: Bool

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
        cursorShapeSupported: Bool = false,
        multiMonitorSupported: Bool = false,
        videoH264Supported: Bool = false,
        videoHevcSupported: Bool = false,
        relativeMouseSupported: Bool = false,
        touchInputSupported: Bool = false,
        mobileAbrSupported: Bool = false,
        hostMacAddress: String? = nil,
        privacyCurtainSupported: Bool = false,
        privacyCurtainActive: Bool = false,
        remoteShellSupported: Bool = false,
        fileBrowserSupported: Bool = false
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
        self.cursorShapeSupported = cursorShapeSupported
        self.multiMonitorSupported = multiMonitorSupported
        self.videoH264Supported = videoH264Supported
        self.videoHevcSupported = videoHevcSupported
        self.relativeMouseSupported = relativeMouseSupported
        self.touchInputSupported = touchInputSupported
        self.mobileAbrSupported = mobileAbrSupported
        self.hostMacAddress = hostMacAddress
        self.privacyCurtainSupported = privacyCurtainSupported
        self.privacyCurtainActive = privacyCurtainActive
        self.remoteShellSupported = remoteShellSupported
        self.fileBrowserSupported = fileBrowserSupported
    }

    public var isViewOnly: Bool {
        !inputAllowed || tokenRole == .viewOnly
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
        case .fit: return "Fit"
        case .fill: return "Fill"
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
