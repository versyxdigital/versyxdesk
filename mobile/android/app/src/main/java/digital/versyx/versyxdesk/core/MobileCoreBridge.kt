package digital.versyx.versyxdesk.core

import digital.versyx.versyxdesk.keymap.KeymapProfile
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
    val clipboardImageSupported: Boolean = false,
    val cursorShapeSupported: Boolean = false,
    val multiMonitorSupported: Boolean = false,
    val fileTransferV2Supported: Boolean = false,
    val maxChunkedFileBytes: Long = 0L,
    val powerActionsSupported: Boolean = false,
    val powerActionsAllowed: Boolean = false,
    val hostMacAddress: String? = null,
    val displayResizeSupported: Boolean = false,
    val displayResizeAllowed: Boolean = false,
    val videoH264Supported: Boolean = false,
    val videoHevcSupported: Boolean = false,
    val videoEncoderName: String? = null,
    val relativeMouseSupported: Boolean = false,
    val penInputSupported: Boolean = false,
    val precisionGestureSupported: Boolean = false,
    val annotationsSupported: Boolean = false,
    val annotationsAllowed: Boolean = false,
    val supportChatSupported: Boolean = false,
    val supportChatAllowed: Boolean = false,
    val touchInputSupported: Boolean = false,
    val mobileAbrSupported: Boolean = false,
    val privacyCurtainSupported: Boolean = false,
    val privacyCurtainAllowed: Boolean = false,
    val privacyCurtainActive: Boolean = false,
    val privacyCurtainLocalInputLocked: Boolean = false,
    val remoteShellSupported: Boolean = false,
    val remoteShellAllowed: Boolean = false,
    val fileBrowserSupported: Boolean = false,
    val fileBrowserAllowed: Boolean = false,
    val gamepadSupported: Boolean = false,
    val gamepadAllowed: Boolean = false,
    val gamepadDriverAvailable: Boolean = false,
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

enum class RemotePenPhase {
    HOVER_ENTER,
    HOVER_MOVE,
    DOWN,
    MOVE,
    UP,
    HOVER_LEAVE,
    CANCEL,
}

data class RemotePenEvent(
    val monitorIndex: Int,
    val x: Int,
    val y: Int,
    val phase: RemotePenPhase,
    val penFlags: Int,
    val pressure: Int,
    val tiltX: Int,
    val tiltY: Int,
    val rotation: Int = 0,
) {
    companion object {
        const val FLAG_BARREL = 0x01
        const val FLAG_INVERTED = 0x02
        const val FLAG_ERASER = 0x04
        const val PRESSURE_MAX = 1024
        const val TILT_MAX = 90
    }
}

object RemoteGamepadBits {
    const val DPAD_UP = 0x0001
    const val DPAD_DOWN = 0x0002
    const val DPAD_LEFT = 0x0004
    const val DPAD_RIGHT = 0x0008
    const val START = 0x0010
    const val BACK = 0x0020
    const val LEFT_THUMB = 0x0040
    const val RIGHT_THUMB = 0x0080
    const val LEFT_SHOULDER = 0x0100
    const val RIGHT_SHOULDER = 0x0200
    const val GUIDE = 0x0400
    const val A = 0x1000
    const val B = 0x2000
    const val X = 0x4000
    const val Y = 0x8000
    const val VALID_MASK = 0xF7FF

    fun labelForMask(mask: Int): String = when (mask and VALID_MASK) {
        A -> "A"
        B -> "B"
        X -> "X"
        Y -> "Y"
        LEFT_SHOULDER -> "LB"
        RIGHT_SHOULDER -> "RB"
        LEFT_THUMB -> "L3"
        RIGHT_THUMB -> "R3"
        START -> "START"
        BACK -> "BACK"
        GUIDE -> "GUIDE"
        DPAD_UP -> "UP"
        DPAD_DOWN -> "DN"
        DPAD_LEFT -> "LT"
        DPAD_RIGHT -> "RT"
        else -> "PAD"
    }
}

data class GamepadReportInfo(
    val slot: Int,
    val connected: Boolean,
    val buttons: Int,
    val leftTrigger: Int,
    val rightTrigger: Int,
    val thumbLx: Short,
    val thumbLy: Short,
    val thumbRx: Short,
    val thumbRy: Short,
    val seq: Int,
)

enum class GamepadStatusKind {
    POLICY,
    SLOT_STATE,
    RUMBLE,
    ERROR,
}

enum class GamepadDriverState {
    NOT_INSTALLED,
    READY,
    ERROR,
}

data class GamepadStatusInfo(
    val kind: GamepadStatusKind,
    val allowed: Boolean,
    val driverState: GamepadDriverState,
    val slot: Int?,
    val connected: Boolean,
    val activeSlotsMask: Int,
    val ledNumber: Int?,
    val largeMotor: Int,
    val smallMotor: Int,
    val errorCode: String?,
    val message: String?,
)

data class PrivacyCurtainStatusInfo(
    val allowed: Boolean,
    val active: Boolean,
    val localInputLocked: Boolean,
    val message: String? = null,
    val error: String? = null,
)

data class AnnotationPointInfo(
    val x: Int,
    val y: Int,
)

data class AnnotationStatusInfo(
    val allowed: Boolean,
    val active: Boolean,
    val capturedInVideo: Boolean,
    val message: String? = null,
    val error: String? = null,
)

data class SupportChatMessageInfo(
    val id: Long,
    val sender: String,
    val senderName: String,
    val text: String,
    val timestampMs: Long,
    val clientMsgId: String? = null,
)

enum class RemotePowerActionKind {
    LOCK,
    SLEEP,
    RESTART,
}

data class RemotePowerActionResult(
    val ok: Boolean,
    val action: RemotePowerActionKind,
    val message: String,
    val error: String? = null,
)

data class DisplayModeEntryInfo(
    val width: Int,
    val height: Int,
    val refreshHz: Int,
)

data class DisplayModeResponseInfo(
    val ok: Boolean,
    val monitorIndex: Int,
    val currentMode: DisplayModeEntryInfo?,
    val currentDpiScalePct: Int?,
    val supportedModes: List<DisplayModeEntryInfo>,
    val modified: Boolean,
    val awaitingConfirm: Boolean,
    val error: String? = null,
)

enum class RemoteShellKind {
    POWER_SHELL,
    WINDOWS_POWER_SHELL,
    CMD;

    fun label(): String = when (this) {
        POWER_SHELL -> "PowerShell 7"
        WINDOWS_POWER_SHELL -> "Windows PowerShell"
        CMD -> "Command Prompt"
    }
}

sealed class RemoteShellEvent {
    data class Opened(
        val shellId: Int,
        val shellKind: RemoteShellKind,
        val shellLabel: String,
        val cwd: String?,
    ) : RemoteShellEvent()
    data class Output(val shellId: Int, val data: ByteArray) : RemoteShellEvent()
    data class Exited(val shellId: Int, val exitCode: Int?, val reason: String?) : RemoteShellEvent()
    data class PolicyChanged(val allowed: Boolean, val message: String?) : RemoteShellEvent()
    data class Error(val shellId: Int, val message: String) : RemoteShellEvent()
    data class SessionDisconnected(val reason: String) : RemoteShellEvent()
}

data class TerminalStyleRunInfo(
    val startByte: Int,
    val endByte: Int,
    val fgRgb: Int,
    val bgRgb: Int?,
    val bold: Boolean,
    val dim: Boolean,
    val italic: Boolean,
    val underline: Boolean,
)

data class TerminalRowInfo(
    val text: String,
    val runs: List<TerminalStyleRunInfo>,
)

data class TerminalSnapshotInfo(
    val cols: Int,
    val rows: Int,
    val title: String?,
    val cursorVisible: Boolean,
    val cursorRow: Int?,
    val cursorCol: Int?,
    val altScreenActive: Boolean,
    val scrollbackLen: Int,
    val totalLines: Int,
    val visibleRows: List<TerminalRowInfo>,
)

interface TerminalEmulatorHandle : Closeable {
    fun feedBytes(bytes: ByteArray)
    fun resize(cols: Int, rows: Int)
    fun clearAll()
    fun snapshot(scrollOffsetFromBottom: Int = 0): TerminalSnapshotInfo
    fun extractPlainText(maxLines: Int = 500): String
    fun title(): String?
    fun cols(): Int
    fun rows(): Int
    fun altScreenActive(): Boolean
    fun cursorVisible(): Boolean
    fun scrollbackLen(): Int
    fun totalLines(): Int
}

data class RemoteFileEntryInfo(
    val name: String,
    val size: Long,
    val modifiedMs: Long,
)

data class FileBrowserRootInfo(
    val label: String,
    val path: String,
)

data class FileBrowserEntryInfo(
    val name: String,
    val isDir: Boolean,
    val size: Long,
    val modifiedMs: Long,
    val readonly: Boolean,
)

data class WalkFileEntryInfo(
    val relativePath: String,
    val size: Long,
    val modifiedMs: Long,
)

data class FileBrowserResponseInfo(
    val ok: Boolean,
    val allowed: Boolean,
    val roots: List<FileBrowserRootInfo>,
    val currentPath: String?,
    val parentPath: String?,
    val entries: List<FileBrowserEntryInfo>,
    val walkFiles: List<WalkFileEntryInfo> = emptyList(),
    val walkEmptyDirs: List<String> = emptyList(),
    val nextCursor: Int? = null,
    val truncated: Boolean = false,
    val message: String? = null,
    val error: String? = null,
)

data class FileTransferAckInfo(
    val filename: String,
    val ok: Boolean,
    val savedPath: String? = null,
    val error: String? = null,
)

data class ChunkedTransferResultInfo(
    val transferId: Long,
    val bytesTransferred: Long,
    val totalBytes: Long,
    val savedPath: String?,
    val sha256Hex: String?,
    val resumedFromBytes: Long,
)

interface FileTransferProgressCallbacks {
    fun onProgress(transferId: Long, bytesTransferred: Long, totalBytes: Long)
    fun onCompleted(transferId: Long, savedPath: String?, sha256Hex: String?)
    fun onFailed(transferId: Long, cancelled: Boolean, detail: String)
}

enum class CompanionApprovalKind {
    AGENT_STEP,
    MCP_CALL,
}

data class CompanionConnectConfig(
    val host: String,
    val port: Int,
    val pinnedCertSha256: String,
    val deviceToken: String,
    val deviceName: String? = null,
    val sshTunnel: SavedSshTunnel? = null,
) {
    override fun toString(): String =
        "CompanionConnectConfig(host=$host, port=$port, pinnedCertSha256=${pinnedCertSha256.take(12)}…, " +
            "deviceToken=[REDACTED], deviceName=$deviceName, sshTunnel=$sshTunnel)"
}

data class CompanionSessionMetaInfo(
    val deviceId: String,
    val deviceLabel: String,
    val desktopVersion: String,
    val desktopName: String,
    val expiresInSecs: Long,
    val certSha256Hex: String,
)

data class CompanionSnapshotResult(
    val bytes: ByteArray,
    val contentType: String,
    val desktopWidth: Int,
    val desktopHeight: Int,
    val frameSeq: Long,
    val inputEpoch: Long,
)

interface CompanionEventCallbacks {
    fun onEventJson(eventType: String, payloadJson: String)
    fun onVaultLocked(reason: String)
    fun onDisconnected(closeCode: Int?, reason: String)
}

interface CompanionClientHandle : Closeable {
    fun meta(): CompanionSessionMetaInfo
    suspend fun startEventsStream(callbacks: CompanionEventCallbacks)
    fun stopEventsStream()
    suspend fun summaryJson(): String
    suspend fun sessionDetailJson(sessionId: String): String
    suspend fun getSnapshot(
        sessionId: String,
        maxWidth: Int? = 960,
        format: String? = "jpeg",
        withGrid: Boolean = false,
    ): CompanionSnapshotResult
    suspend fun getCoopJson(sessionId: String): String
    suspend fun postCoopNoteJson(sessionId: String, text: String, author: String? = null): String
    suspend fun takeOverSessionJson(sessionId: String): String
    suspend fun listThreadsJson(hostId: String? = null, includeArchived: Boolean = false): String
    suspend fun createThreadJson(hostId: String, title: String? = null): String
    suspend fun getThreadJson(threadId: String): String
    suspend fun patchThreadJson(threadId: String, title: String? = null, archived: Boolean? = null): String
    suspend fun deleteThread(threadId: String)
    suspend fun branchThreadJson(threadId: String, messageId: String, title: String? = null): String
    suspend fun sendThreadMessageJson(threadId: String, requestJson: String): String
    suspend fun listPlaybooksJson(hostId: String? = null): String
    suspend fun runPlaybookJson(playbookId: String, requestJson: String): String
    suspend fun listRunsJson(sessionId: String? = null, includeHistory: Boolean = true): String
    suspend fun getRunJson(runId: String, includeScreenshots: Boolean = false): String
    suspend fun stopRunsJson(sessionId: String? = null, runId: String? = null, all: Boolean = false): String
    suspend fun listApprovalsJson(): String
    suspend fun resolveApproval(
        kind: CompanionApprovalKind,
        sessionId: String?,
        itemId: String,
        approved: Boolean,
    )
    suspend fun logout()
}

enum class ViewportScaleMode {
    FIT,
    FILL,
    ONE_TO_ONE;

    fun displayLabel(): String = when (this) {
        FIT -> L10n.tr("mobile.session.scale_fit", "Fit")
        FILL -> L10n.tr("mobile.session.scale_fill", "Fill")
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
    fun onClipboardImage(pngBytes: ByteArray, width: Int, height: Int) {}
    fun onTelemetry(telemetry: SessionTelemetryInfo)
    fun onVideoCodecStatus(status: VideoCodecStatusInfo)
    fun onGamepadStatus(status: GamepadStatusInfo) {}
    fun onPrivacyCurtainStatus(status: PrivacyCurtainStatusInfo) {}
    fun onAnnotationStatus(status: AnnotationStatusInfo) {}
    fun onSupportChat(message: SupportChatMessageInfo) {}
    fun onShellEvent(event: RemoteShellEvent) {}
    fun onFileTransferAck(ack: FileTransferAckInfo) {}
    fun onDisplayModeUpdate(response: DisplayModeResponseInfo) {}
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
    fun sendPenEvent(event: RemotePenEvent): Boolean = false
    fun sendGamepadEvent(report: GamepadReportInfo) {}
    fun sendKey(keysym: Int, pressed: Boolean)
    fun sendKeyName(keyName: String, pressed: Boolean)
    fun sendText(text: String)
    fun sendHotkey(keys: List<String>)
    fun sendClipboardText(text: String)
    fun sendClipboardImage(pngBytes: ByteArray) {}
    fun selectMonitor(monitorIndex: Int)
    fun requestKeyframe()
    fun requestResize(width: Int, height: Int)
    fun setAudioEnabled(enabled: Boolean)
    fun setVideoCodecConfig(config: VideoCodecSettings)
    fun reportVideoDecodeOk()
    fun reportVideoDecodeError(monitorIndex: Int): VideoCodecPreference

    fun setPrivacyCurtain(enabled: Boolean, lockLocalInput: Boolean) {}
    fun sendLaserMove(monitorIndex: Int, x: Int, y: Int, colorRgb: Int): Boolean = false
    fun sendLaserOff(): Boolean = false
    fun sendAnnotationStroke(
        strokeId: Long,
        monitorIndex: Int,
        colorRgb: Int,
        thicknessPx: Int,
        points: List<AnnotationPointInfo>,
        finished: Boolean,
    ): Boolean = false
    fun sendAnnotationClear(): Boolean = false
    fun sendSupportChat(text: String, clientMsgId: String? = null) {}

    suspend fun requestPowerAction(action: RemotePowerActionKind): RemotePowerActionResult =
        RemotePowerActionResult(false, action, "", "Not supported")

    suspend fun requestDisplayModes(monitorIndex: Int): DisplayModeResponseInfo =
        DisplayModeResponseInfo(false, monitorIndex, null, null, emptyList(), false, false, "Not supported")

    suspend fun applyDisplayMode(
        monitorIndex: Int,
        width: Int,
        height: Int,
        refreshHz: Int? = null,
        dpiScalePct: Int? = null,
        autoRestoreOnDisconnect: Boolean = true,
    ): DisplayModeResponseInfo =
        DisplayModeResponseInfo(false, monitorIndex, null, null, emptyList(), false, false, "Not supported")

    suspend fun confirmDisplayMode(monitorIndex: Int): DisplayModeResponseInfo =
        DisplayModeResponseInfo(false, monitorIndex, null, null, emptyList(), false, false, "Not supported")

    suspend fun restoreDisplayMode(monitorIndex: Int): DisplayModeResponseInfo =
        DisplayModeResponseInfo(false, monitorIndex, null, null, emptyList(), false, false, "Not supported")

    fun shellOpen(
        shellId: Int,
        kind: RemoteShellKind,
        cols: Int,
        rows: Int,
        initialCwd: String? = null,
    ) {}
    fun shellSendInput(shellId: Int, data: ByteArray) {}
    fun shellResize(shellId: Int, cols: Int, rows: Int) {}
    fun shellClose(shellId: Int) {}

    fun sendFileSmall(filename: String, data: ByteArray) {}
    suspend fun listRemoteFiles(): List<RemoteFileEntryInfo> = emptyList()
    suspend fun browseRemoteRoots(): FileBrowserResponseInfo =
        FileBrowserResponseInfo(false, false, emptyList(), null, null, emptyList(), error = "Not supported")
    suspend fun browseRemoteDir(path: String): FileBrowserResponseInfo =
        FileBrowserResponseInfo(false, false, emptyList(), path, null, emptyList(), error = "Not supported")
    suspend fun createRemoteDir(parentPath: String, name: String): FileBrowserResponseInfo =
        FileBrowserResponseInfo(false, false, emptyList(), parentPath, null, emptyList(), error = "Not supported")
    suspend fun renameRemoteEntry(path: String, newName: String): FileBrowserResponseInfo =
        FileBrowserResponseInfo(false, false, emptyList(), null, null, emptyList(), error = "Not supported")
    suspend fun deleteRemoteEntry(path: String): FileBrowserResponseInfo =
        FileBrowserResponseInfo(false, false, emptyList(), null, null, emptyList(), error = "Not supported")
    suspend fun walkRemoteFolder(
        baseDir: String?,
        folderName: String,
        cursor: Int = 0,
        maxEntries: Int = 256,
    ): FileBrowserResponseInfo =
        FileBrowserResponseInfo(false, false, emptyList(), baseDir, null, emptyList(), error = "Not supported")

    fun allocateTransferId(): Long = 0L
    suspend fun uploadFileChunked(
        transferId: Long,
        localPath: String,
        filename: String,
        remoteDir: String? = null,
        relativePath: String? = null,
        observer: FileTransferProgressCallbacks? = null,
    ): ChunkedTransferResultInfo =
        throw CoreBridgeException(CoreBridgeException.Kind.UNSUPPORTED_BY_HOST, "Not supported")
    suspend fun downloadFileChunked(
        transferId: Long,
        remoteFilename: String,
        remoteDir: String? = null,
        localDestPath: String,
        observer: FileTransferProgressCallbacks? = null,
    ): ChunkedTransferResultInfo =
        throw CoreBridgeException(CoreBridgeException.Kind.UNSUPPORTED_BY_HOST, "Not supported")
    fun cancelFileTransfer(transferId: Long) {}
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
 * Seam between Android UI/media/input/companion layers and the UniFFI-generated
 * `uniffi.versyxdesk_mobile_core` Rust SDK. Production code injects [UniFfiMobileCoreBridge];
 * unit and Robolectric tests inject deterministic fakes with zero native `.so` requirement.
 */
interface MobileCoreBridge {
    fun initCore(): String
    fun coreVersion(): String

    fun connectSession(
        options: SessionConnectOptions,
        callbacks: DesktopSessionCallbacks,
    ): DesktopSessionHandle

    suspend fun connectCompanion(config: CompanionConnectConfig): CompanionClientHandle

    fun createOpusDecoder(): OpusDecoderHandle
    fun createTerminalEmulator(cols: Int, rows: Int): TerminalEmulatorHandle
    fun encodeTerminalKeystroke(
        key: String,
        keyChar: String? = null,
        ctrl: Boolean = false,
        alt: Boolean = false,
        shift: Boolean = false,
    ): ByteArray?

    fun parseAnnexBAccessUnit(
        codec: ActiveVideoCodec,
        annexB: ByteArray,
    ): ParsedVideoAccessUnit

    fun parseVersyxUri(raw: String): ParsedVersyxUri
    fun normalizeCertFingerprint(raw: String): String
    fun hashClipboardImageRgbaSha256(pngBytes: ByteArray): String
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

    fun defaultKeymapPresets(): List<KeymapProfile>
    fun validateKeymapProfile(profile: KeymapProfile): KeymapProfile
    fun importKeymapProfileJson(json: String): KeymapProfile
    fun exportKeymapProfileJson(profile: KeymapProfile): String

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
    fun i18nSystemDefaultLabel(uiLocaleBcp47: String, detectedOsBcp47: String): String
}
