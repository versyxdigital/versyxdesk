package digital.versyx.versyxdesk.core

import java.io.Closeable

enum class VideoCodecPreference {
    AUTO,
    TILES,
    H264,
    HEVC,
}

enum class ActiveVideoCodec {
    TILES,
    H264,
    HEVC;

    fun badgeLabel(): String = when (this) {
        TILES -> "LZ4"
        H264 -> "H.264"
        HEVC -> "HEVC"
    }
}

enum class HdrToneMap {
    ACES,
    REINHARD,
}

data class VideoCodecSettings(
    val mode: VideoCodecPreference = VideoCodecPreference.AUTO,
    val maxBitrateKbps: Int = 0,
    val losslessTextRefinement: Boolean = true,
    val hdrToneMap: HdrToneMap = HdrToneMap.ACES,
    val minBitrateKbps: Int = 0,
    val maxFps: Int = 0,
    val keyframeIntervalSecs: Int = 0,
    val lowBandwidthProfile: Boolean = false,
)

data class VideoCodecStatusInfo(
    val activeCodec: ActiveVideoCodec = ActiveVideoCodec.TILES,
    val hardwareAccelerated: Boolean = false,
    val encoderName: String? = null,
    val targetBitrateKbps: Int = 0,
    val losslessTextRefinement: Boolean = true,
    val h264Supported: Boolean = false,
    val hevcSupported: Boolean = false,
    val hdrActive: Boolean = false,
    val lowBandwidthProfile: Boolean = false,
    val effectiveFps: Int = 60,
)

data class EncodedVideoFrame(
    val monitorIndex: Int,
    val codec: ActiveVideoCodec,
    val width: Int,
    val height: Int,
    val seq: Long,
    val isKeyframe: Boolean,
    val bitrateKbps: Int,
    val annexB: ByteArray,
)

data class ParsedVideoAccessUnit(
    val codec: ActiveVideoCodec,
    val vps: List<ByteArray>,
    val sps: List<ByteArray>,
    val pps: List<ByteArray>,
    val csd0: ByteArray,
    val csd1: ByteArray,
    val avccSampleData: ByteArray,
    val isIdr: Boolean,
    val hasParameterSets: Boolean,
    val vclNalCount: Int,
    val totalNalCount: Int,
)

data class MoveRectPatch(
    val srcX: Int,
    val srcY: Int,
    val dstX: Int,
    val dstY: Int,
    val width: Int,
    val height: Int,
)

data class DirtyTilePatch(
    val x: Int,
    val y: Int,
    val width: Int,
    val height: Int,
    val rgba: ByteArray,
)

data class TileOverlayFrame(
    val monitorIndex: Int,
    val frameWidth: Int,
    val frameHeight: Int,
    val seq: Long,
    val isFullFrame: Boolean,
    val moves: List<MoveRectPatch>,
    val tiles: List<DirtyTilePatch>,
)

data class RgbaDesktopFrame(
    val monitorIndex: Int,
    val width: Int,
    val height: Int,
    val seq: Long,
    val rgba: ByteArray,
)

data class RemoteCursorInfo(
    val shapeId: Long,
    val visible: Boolean,
    val standardKind: String,
    val width: Int,
    val height: Int,
    val hotspotX: Int,
    val hotspotY: Int,
    val rgba: ByteArray?,
)

sealed class IncomingAudioPacket {
    data class Opus(val seq: Long, val payload: ByteArray) : IncomingAudioPacket()
    data class PcmStereo48k(val seq: Long, val samples: FloatArray) : IncomingAudioPacket()
}

data class AudioStatusInfo(
    val supported: Boolean,
    val allowed: Boolean,
    val active: Boolean,
    val message: String? = null,
)

data class MonitorDescriptor(
    val index: Int,
    val name: String,
    val x: Int,
    val y: Int,
    val width: Int,
    val height: Int,
    val isPrimary: Boolean,
    val isHdr: Boolean,
)

sealed class SessionLifecycleState {
    data object Connecting : SessionLifecycleState()
    data class ApprovalPending(val timeoutSecs: Int) : SessionLifecycleState()
    data object Connected : SessionLifecycleState()
    data class Reconnecting(
        val attempt: Int,
        val maxAttempts: Int,
        val delayMs: Long,
        val reason: String,
    ) : SessionLifecycleState()
    data class Disconnected(
        val reason: String?,
        val recoverable: Boolean,
    ) : SessionLifecycleState()
}

data class SessionCapabilitiesInfo(
    val protocol: TargetProtocol,
    val width: Int,
    val height: Int,
    val hostName: String,
    val hostVersion: String? = null,
    val monitors: List<MonitorDescriptor> = emptyList(),
    val activeMonitor: Int = 0,
    val activeTransport: ActiveTransport = ActiveTransport.TCP,
    val tokenRole: TokenRoleKind? = null,
    val tokenLabel: String? = null,
    val tokenExpiresAt: String? = null,
    val inputAllowed: Boolean = true,
    val clipboardAllowed: Boolean = true,
    val filesAllowed: Boolean = false,
    val audioSupported: Boolean = false,
    val audioAllowed: Boolean = false,
    val cursorShapeSupported: Boolean = false,
    val multiMonitorSupported: Boolean = false,
    val videoH264Supported: Boolean = false,
    val videoHevcSupported: Boolean = false,
    val videoEncoderName: String? = null,
    val relativeMouseSupported: Boolean = false,
    val touchInputSupported: Boolean = false,
    val mobileAbrSupported: Boolean = false,
    val privacyCurtainSupported: Boolean = false,
    val privacyCurtainActive: Boolean = false,
    val remoteShellSupported: Boolean = false,
    val fileBrowserSupported: Boolean = false,
    val gamepadSupported: Boolean = false,
)

data class SessionTelemetryInfo(
    val rttMs: Int? = null,
    val fps: Float = 0f,
    val rxBytesPerSec: Long = 0L,
    val audioBytesPerSec: Long = 0L,
    val hostCpuPercent: Float? = null,
    val hostRamPercent: Float? = null,
    val quicLostPackets: Long? = null,
    val quicCwndBytes: Long? = null,
)

enum class TouchContactPhase {
    DOWN,
    MOVE,
    UP,
    CANCEL,
}

data class RemoteTouchContact(
    val contactId: Int,
    val phase: TouchContactPhase,
    val flags: Int,
    val x: Int,
    val y: Int,
    val contactWidth: Int,
    val contactHeight: Int,
    val pressure: Int,
)

enum class ViewportScaleMode {
    FIT,
    FILL,
    ONE_TO_ONE;

    fun displayLabel(): String = when (this) {
        FIT -> "Fit"
        FILL -> "Fill"
        ONE_TO_ONE -> "1:1"
    }
}

data class ViewportLayoutRect(
    val viewportW: Float,
    val viewportH: Float,
    val desktopW: Int,
    val desktopH: Int,
    val scaleMode: ViewportScaleMode,
    val baseScale: Float,
    val zoom: Float,
    val effectiveScale: Float,
    val renderedW: Float,
    val renderedH: Float,
    val offsetX: Float,
    val offsetY: Float,
    val panX: Float,
    val panY: Float,
    val bottomInsetH: Float,
)

data class ViewportTransformState(
    val zoom: Float = 1f,
    val panX: Float = 0f,
    val panY: Float = 0f,
)

data class DesktopCoordinate(
    val x: Int,
    val y: Int,
    val inBounds: Boolean,
)

data class LocaleChoice(
    val bcp47: String,
    val nativeName: String,
    val englishName: String,
    val localizedName: String,
    val pickerLabel: String,
)

data class SessionConnectOptions(
    val target: SavedTarget,
    val clientName: String = "VersyxDesk Android",
    val hardwareVideoH264: Boolean = true,
    val hardwareVideoHevc: Boolean = false,
    val multiMonitorVideo: Boolean = false,
    val initialVideoConfig: VideoCodecSettings? = null,
    val autoReconnect: Boolean = true,
    val enableTouchInput: Boolean = true,
    val enableGamepad: Boolean = false,
    val enableMobileAbr: Boolean = true,
)

interface DesktopSessionCallbacks {
    fun onStateChanged(state: SessionLifecycleState)
    fun onReady(capabilities: SessionCapabilitiesInfo)
    fun onVideoFrame(frame: EncodedVideoFrame)
    fun onTileOverlay(overlay: TileOverlayFrame)
    fun onRgbaFrame(frame: RgbaDesktopFrame)
    fun onCursorShape(cursor: RemoteCursorInfo)
    fun onAudioPacket(packet: IncomingAudioPacket)
    fun onAudioStatus(status: AudioStatusInfo)
    fun onMonitorsChanged(
        monitors: List<MonitorDescriptor>,
        activeMonitor: Int,
        width: Int,
        height: Int,
    )
    fun onClipboardText(text: String)
    fun onTelemetry(telemetry: SessionTelemetryInfo)
    fun onVideoCodecStatus(status: VideoCodecStatusInfo)
    fun onError(message: String)
}

interface DesktopSessionHandle : Closeable {
    fun disconnect()
    fun setNetworkChanged()
    fun sendMouse(x: Int, y: Int, buttonMask: Int)
    fun sendWheel(x: Int, y: Int, buttonMask: Int, deltaY: Short, deltaX: Short)
    fun sendMonitorMouse(
        monitorIndex: Int,
        x: Int,
        y: Int,
        buttonMask: Int,
        deltaY: Short,
        deltaX: Short,
    )
    fun sendRelativeMouse(
        dx: Int,
        dy: Int,
        buttonMask: Int,
        deltaY: Short,
        deltaX: Short,
    ): Boolean
    fun sendTouchEvent(monitorIndex: Int, contacts: List<RemoteTouchContact>)
    fun sendKey(keysym: Int, pressed: Boolean)
    fun sendKeyName(keyName: String, pressed: Boolean)
    fun sendText(text: String)
    fun sendHotkey(keys: List<String>)
    fun sendClipboardText(text: String)
    fun selectMonitor(monitorIndex: Int)
    fun requestKeyframe()
    fun requestResize(width: Int, height: Int)
    fun setAudioEnabled(enabled: Boolean)
    fun setVideoCodecConfig(config: VideoCodecSettings)
    fun reportVideoDecodeOk()
    fun reportVideoDecodeError(monitorIndex: Int): VideoCodecPreference
}

interface OpusDecoderHandle : Closeable {
    fun decodeFrame(opusPayload: ByteArray): FloatArray
    fun decodePlc(): FloatArray
    fun reset()
}

class CoreBridgeException(
    val kind: Kind,
    message: String,
    val retryAfterSecs: Long? = null,
    cause: Throwable? = null,
) : Exception(message, cause) {
    enum class Kind {
        INVALID_ARGUMENT,
        NETWORK,
        TLS_CERT_PIN_MISMATCH,
        AUTH_FAILED,
        VAULT_LOCKED,
        RATE_LIMITED,
        UNSUPPORTED_BY_HOST,
        PERMISSION_DENIED,
        NOT_FOUND,
        CONFLICT,
        TIMEOUT,
        DISCONNECTED,
        CODEC,
        BACKUP,
        INTERNAL,
    }
}

/**
 * Seam between Android UI/media/input layers and the UniFFI-generated `uniffi.versyxdesk_mobile_core`
 * Rust SDK. Production code injects [UniFfiMobileCoreBridge]; unit and Robolectric tests inject
 * deterministic fakes with zero native `.so` requirement.
 */
interface MobileCoreBridge {
    fun initCore(): String
    fun coreVersion(): String

    fun connectSession(
        options: SessionConnectOptions,
        callbacks: DesktopSessionCallbacks,
    ): DesktopSessionHandle

    fun createOpusDecoder(): OpusDecoderHandle

    fun parseAnnexBAccessUnit(
        codec: ActiveVideoCodec,
        annexB: ByteArray,
    ): ParsedVideoAccessUnit

    fun parseVersyxUri(raw: String): ParsedVersyxUri
    fun normalizeCertFingerprint(raw: String): String
    fun sendWakeOnLan(macAddress: String, broadcastOverride: String? = null): WolDispatchResult

    suspend fun discoverNearbyHosts(timeoutMs: Long = 1500L): List<DiscoveredTarget>
    suspend fun probeSshHostKey(
        jumpHost: String,
        jumpPort: Int,
        timeoutMs: Long = 5000L,
    ): SshProbeResult

    suspend fun probeHostsReachability(
        targets: List<SavedTarget>,
        timeoutMs: Long? = 1500L,
    ): List<HostReachabilityInfo>

    fun decryptBackupArchive(rawBytes: ByteArray, passphrase: String): BackupImportData
    fun createEncryptedBackupArchive(
        includeHostSecrets: Boolean,
        targets: List<SavedTarget>,
        keyDeck: List<CustomShortcutButton>,
        uiLanguage: String?,
        passphrase: String,
    ): ByteArray

    fun defaultMobileKeyDeck(): List<CustomShortcutButton>
    fun validateKeyDeckEntry(entry: CustomShortcutButton): CustomShortcutButton

    fun computeViewportLayout(
        viewportW: Float,
        viewportH: Float,
        desktopW: Int,
        desktopH: Int,
        scaleMode: ViewportScaleMode,
        zoom: Float,
        panX: Float,
        panY: Float,
        bottomInsetH: Float,
    ): ViewportLayoutRect

    fun applyPinchZoom(
        layout: ViewportLayoutRect,
        targetZoom: Float,
        focusX: Float,
        focusY: Float,
    ): ViewportTransformState

    fun viewportPointToDesktop(
        viewX: Float,
        viewY: Float,
        layout: ViewportLayoutRect,
    ): DesktopCoordinate

    fun computeKeyboardSafePan(
        viewportW: Float,
        viewportH: Float,
        keyboardInsetH: Float,
        toolbarH: Float,
        cursorDesktopX: Int,
        cursorDesktopY: Int,
        layout: ViewportLayoutRect,
    ): ViewportTransformState

    fun i18nT(localeBcp47: String, key: String): String?
    fun i18nTFmt(localeBcp47: String, key: String, args: Map<String, String>): String?
    fun i18nTPlural(
        localeBcp47: String,
        key: String,
        count: Long,
        args: Map<String, String> = emptyMap(),
    ): String?
    fun i18nSupportedLocales(uiLocaleBcp47: String): List<LocaleChoice>
    fun i18nResolveOsLocale(osTag: String): String
}
