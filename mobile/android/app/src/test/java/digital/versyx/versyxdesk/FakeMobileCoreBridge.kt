package digital.versyx.versyxdesk

import digital.versyx.versyxdesk.core.ActiveVideoCodec
import digital.versyx.versyxdesk.core.AnnotationPointInfo
import digital.versyx.versyxdesk.core.BackupImportData
import digital.versyx.versyxdesk.core.ChunkedTransferResultInfo
import digital.versyx.versyxdesk.core.CompanionApprovalKind
import digital.versyx.versyxdesk.core.CompanionClientHandle
import digital.versyx.versyxdesk.core.CompanionConnectConfig
import digital.versyx.versyxdesk.core.CompanionEventCallbacks
import digital.versyx.versyxdesk.core.CompanionSessionMetaInfo
import digital.versyx.versyxdesk.core.CompanionSnapshotResult
import digital.versyx.versyxdesk.core.CoreBridgeException
import digital.versyx.versyxdesk.core.CustomShortcutButton
import digital.versyx.versyxdesk.core.DesktopCoordinate
import digital.versyx.versyxdesk.core.DesktopSessionCallbacks
import digital.versyx.versyxdesk.core.DesktopSessionHandle
import digital.versyx.versyxdesk.core.DiscoveredTarget
import digital.versyx.versyxdesk.core.DisplayModeEntryInfo
import digital.versyx.versyxdesk.core.DisplayModeResponseInfo
import digital.versyx.versyxdesk.core.FileBrowserEntryInfo
import digital.versyx.versyxdesk.core.FileBrowserResponseInfo
import digital.versyx.versyxdesk.core.FileBrowserRootInfo
import digital.versyx.versyxdesk.core.FileTransferProgressCallbacks
import digital.versyx.versyxdesk.core.GamepadReportInfo
import digital.versyx.versyxdesk.core.HostReachabilityInfo
import digital.versyx.versyxdesk.core.HostReachabilityState
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.core.LocaleChoice
import digital.versyx.versyxdesk.core.MobileCoreBridge
import digital.versyx.versyxdesk.core.OpusDecoderHandle
import digital.versyx.versyxdesk.core.ParsedCompanionPairing
import digital.versyx.versyxdesk.core.ParsedHostPairing
import digital.versyx.versyxdesk.core.ParsedVersyxUri
import digital.versyx.versyxdesk.core.ParsedVideoAccessUnit
import digital.versyx.versyxdesk.core.RemotePenEvent
import digital.versyx.versyxdesk.core.RemotePowerActionKind
import digital.versyx.versyxdesk.core.RemotePowerActionResult
import digital.versyx.versyxdesk.core.RemoteShellKind
import digital.versyx.versyxdesk.core.RemoteTouchContact
import digital.versyx.versyxdesk.core.SavedTarget
import digital.versyx.versyxdesk.core.SessionConnectOptions
import digital.versyx.versyxdesk.core.SshProbeResult
import digital.versyx.versyxdesk.core.TerminalEmulatorHandle
import digital.versyx.versyxdesk.core.TerminalRowInfo
import digital.versyx.versyxdesk.core.TerminalSnapshotInfo
import digital.versyx.versyxdesk.core.TerminalStyleRunInfo
import digital.versyx.versyxdesk.core.TokenRoleKind
import digital.versyx.versyxdesk.core.VideoCodecPreference
import digital.versyx.versyxdesk.core.VideoCodecSettings
import digital.versyx.versyxdesk.core.ViewportLayoutRect
import digital.versyx.versyxdesk.core.ViewportScaleMode
import digital.versyx.versyxdesk.core.ViewportTransformState
import digital.versyx.versyxdesk.core.WalkFileEntryInfo
import digital.versyx.versyxdesk.core.WolDispatchResult
import digital.versyx.versyxdesk.keymap.KeymapAction
import digital.versyx.versyxdesk.keymap.KeymapButtonShape
import digital.versyx.versyxdesk.keymap.KeymapControl
import digital.versyx.versyxdesk.keymap.KeymapControlKind
import digital.versyx.versyxdesk.keymap.KeymapProfile
import digital.versyx.versyxdesk.keymap.KeymapRadialSlice
import digital.versyx.versyxdesk.keymap.KeymapStickSide
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import java.io.File
import java.security.MessageDigest
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

class FakeDesktopSessionHandle(
    var allowRelativeMouse: Boolean = true,
    var allowPenEvents: Boolean = true,
) : DesktopSessionHandle {
    data class MouseCall(val x: Int, val y: Int, val buttonMask: Int)
    data class RelMouseCall(val dx: Int, val dy: Int, val buttonMask: Int, val deltaY: Short, val deltaX: Short)
    data class WheelCall(val x: Int, val y: Int, val buttonMask: Int, val deltaY: Short, val deltaX: Short)
    data class KeyCall(val keyName: String, val pressed: Boolean)

    val mouseCalls = mutableListOf<MouseCall>()
    val relativeMouseCalls = mutableListOf<RelMouseCall>()
    val wheelCalls = mutableListOf<WheelCall>()
    val touchBatches = mutableListOf<Pair<Int, List<RemoteTouchContact>>>()
    val penEvents = mutableListOf<RemotePenEvent>()
    val gamepadReports = mutableListOf<GamepadReportInfo>()
    val keyCalls = mutableListOf<KeyCall>()
    val typedTexts = mutableListOf<String>()
    val hotkeys = mutableListOf<List<String>>()
    val clipboardTexts = mutableListOf<String>()
    val clipboardImages = mutableListOf<ByteArray>()
    val annotationStrokes = mutableListOf<Pair<Long, List<AnnotationPointInfo>>>()
    val supportChats = mutableListOf<String>()
    val cancelledTransfers = mutableListOf<Long>()
    val uploadedFiles = mutableListOf<Pair<String, String?>>()
    val downloadedFiles = mutableListOf<Pair<String, String?>>()
    val powerActions = mutableListOf<RemotePowerActionKind>()
    var walkPages: Map<Int, FileBrowserResponseInfo> = emptyMap()
    var keyframeRequests = 0
    var decodeOkCount = 0
    var decodeErrorCount = 0
    var networkChangedCount = 0
    var disconnected = false
    private var nextTransferId = 100L

    override fun disconnect() {
        disconnected = true
    }

    override fun setNetworkChanged() {
        networkChangedCount += 1
    }

    override fun sendMouse(x: Int, y: Int, buttonMask: Int) {
        mouseCalls += MouseCall(x, y, buttonMask)
    }

    override fun sendWheel(x: Int, y: Int, buttonMask: Int, deltaY: Short, deltaX: Short) {
        wheelCalls += WheelCall(x, y, buttonMask, deltaY, deltaX)
    }

    override fun sendMonitorMouse(
        monitorIndex: Int,
        x: Int,
        y: Int,
        buttonMask: Int,
        deltaY: Short,
        deltaX: Short,
    ) {
        mouseCalls += MouseCall(x, y, buttonMask)
    }

    override fun sendRelativeMouse(
        dx: Int,
        dy: Int,
        buttonMask: Int,
        deltaY: Short,
        deltaX: Short,
    ): Boolean {
        if (!allowRelativeMouse) return false
        relativeMouseCalls += RelMouseCall(dx, dy, buttonMask, deltaY, deltaX)
        return true
    }

    override fun sendTouchEvent(monitorIndex: Int, contacts: List<RemoteTouchContact>) {
        touchBatches += monitorIndex to contacts
    }

    override fun sendPenEvent(event: RemotePenEvent): Boolean {
        if (!allowPenEvents) return false
        penEvents += event
        return true
    }

    override fun sendGamepadEvent(report: GamepadReportInfo) {
        gamepadReports += report
    }

    override fun sendKey(keysym: Int, pressed: Boolean) {
        keyCalls += KeyCall("0x${keysym.toString(16)}", pressed)
    }

    override fun sendKeyName(keyName: String, pressed: Boolean) {
        keyCalls += KeyCall(keyName, pressed)
    }

    override fun sendText(text: String) {
        typedTexts += text
    }

    override fun sendHotkey(keys: List<String>) {
        hotkeys += keys
    }

    override fun sendClipboardText(text: String) {
        clipboardTexts += text
    }

    override fun sendClipboardImage(pngBytes: ByteArray) {
        clipboardImages += pngBytes
    }

    override fun selectMonitor(monitorIndex: Int) {}
    override fun requestKeyframe() {
        keyframeRequests += 1
    }
    override fun requestResize(width: Int, height: Int) {}
    override fun setAudioEnabled(enabled: Boolean) {}
    override fun setVideoCodecConfig(config: VideoCodecSettings) {}

    override fun reportVideoDecodeOk() {
        decodeOkCount += 1
        decodeErrorCount = 0
    }

    override fun reportVideoDecodeError(monitorIndex: Int): VideoCodecPreference {
        decodeErrorCount += 1
        return if (decodeErrorCount >= 5) VideoCodecPreference.H264 else VideoCodecPreference.AUTO
    }

    override fun sendAnnotationStroke(
        strokeId: Long,
        monitorIndex: Int,
        colorRgb: Int,
        thicknessPx: Int,
        points: List<AnnotationPointInfo>,
        finished: Boolean,
    ): Boolean {
        annotationStrokes += strokeId to points
        return true
    }

    override fun sendSupportChat(text: String, clientMsgId: String?) {
        supportChats += text
    }

    override suspend fun requestPowerAction(action: RemotePowerActionKind): RemotePowerActionResult {
        powerActions += action
        return RemotePowerActionResult(true, action, "Executed $action", null)
    }

    override suspend fun requestDisplayModes(monitorIndex: Int): DisplayModeResponseInfo =
        DisplayModeResponseInfo(
            ok = true,
            monitorIndex = monitorIndex,
            currentMode = DisplayModeEntryInfo(1920, 1080, 60),
            currentDpiScalePct = 100,
            supportedModes = listOf(DisplayModeEntryInfo(1920, 1080, 60), DisplayModeEntryInfo(2560, 1440, 60)),
            modified = false,
            awaitingConfirm = false,
        )

    override suspend fun browseRemoteRoots(): FileBrowserResponseInfo =
        FileBrowserResponseInfo(
            ok = true,
            allowed = true,
            roots = listOf(FileBrowserRootInfo("C:", "C:\\")),
            currentPath = "C:\\Users\\Demo",
            parentPath = "C:\\Users",
            entries = listOf(FileBrowserEntryInfo("report.txt", false, 1024L, 0L, false)),
        )

    override suspend fun walkRemoteFolder(
        baseDir: String?,
        folderName: String,
        cursor: Int,
        maxEntries: Int,
    ): FileBrowserResponseInfo =
        walkPages[cursor] ?: FileBrowserResponseInfo(
            ok = true,
            allowed = true,
            roots = emptyList(),
            currentPath = baseDir,
            parentPath = null,
            entries = emptyList(),
            walkFiles = listOf(WalkFileEntryInfo("sub\\demo.txt", 128L, 0L)),
            nextCursor = null,
            truncated = false,
        )

    override fun allocateTransferId(): Long = nextTransferId++

    override suspend fun uploadFileChunked(
        transferId: Long,
        localPath: String,
        filename: String,
        remoteDir: String?,
        relativePath: String?,
        observer: FileTransferProgressCallbacks?,
    ): ChunkedTransferResultInfo {
        val len = File(localPath).length().coerceAtLeast(1L)
        uploadedFiles += filename to remoteDir
        observer?.onProgress(transferId, len / 2, len)
        observer?.onCompleted(transferId, remoteDir ?: filename, "abcdef0123456789")
        return ChunkedTransferResultInfo(transferId, len, len, remoteDir ?: filename, "abcdef0123456789", 0L)
    }

    override suspend fun downloadFileChunked(
        transferId: Long,
        remoteFilename: String,
        remoteDir: String?,
        localDestPath: String,
        observer: FileTransferProgressCallbacks?,
    ): ChunkedTransferResultInfo {
        downloadedFiles += remoteFilename to remoteDir
        File(localDestPath).writeText("demo-content")
        observer?.onProgress(transferId, 6L, 12L)
        observer?.onCompleted(transferId, localDestPath, "0123456789abcdef")
        return ChunkedTransferResultInfo(transferId, 12L, 12L, localDestPath, "0123456789abcdef", 0L)
    }

    override fun cancelFileTransfer(transferId: Long) {
        cancelledTransfers += transferId
    }

    override fun close() {
        disconnected = true
    }
}

class FakeCompanionClientHandle : CompanionClientHandle {
    var summaryResponseJson: String = """{"desktopVersion":"0.3.0","desktopName":"Workstation","vaultLocked":false,"hosts":[],"sessions":[],"activeRuns":[],"pendingApprovals":[],"recentAlerts":[]}"""
    var threadsResponseJson: String = """[{"id":"thr-1","hostId":"h-1","title":"Build Check","archived":false,"messageCount":2,"updatedAt":"2026-01-01T00:00:00Z"}]"""
    var playbooksResponseJson: String = """[{"id":"pb-1","name":"Deploy","description":"Run deploy","params":[]}]"""
    var nextError: Exception? = null
    var resolvedApprovals = mutableListOf<Triple<CompanionApprovalKind, String, Boolean>>()
    var stopAllCalls = 0
    var takeOverSessions = mutableListOf<String>()
    var streamCallbacks: CompanionEventCallbacks? = null
    var closed = false

    override fun meta(): CompanionSessionMetaInfo = CompanionSessionMetaInfo(
        deviceId = "cdev-test01",
        deviceLabel = "Pixel Test",
        desktopVersion = "0.3.0",
        desktopName = "Workstation",
        expiresInSecs = 3600L,
        certSha256Hex = "a".repeat(64),
    )

    override suspend fun startEventsStream(callbacks: CompanionEventCallbacks) {
        streamCallbacks = callbacks
    }

    override fun stopEventsStream() {
        streamCallbacks = null
    }

    override suspend fun summaryJson(): String {
        nextError?.let { throw it }
        return summaryResponseJson
    }
    override suspend fun sessionDetailJson(sessionId: String): String = "{}"
    override suspend fun getSnapshot(sessionId: String, maxWidth: Int?, format: String?, withGrid: Boolean): CompanionSnapshotResult =
        CompanionSnapshotResult(byteArrayOf(0xFF.toByte(), 0xD8.toByte()), "image/jpeg", 1920, 1080, 1L, 1L)
    override suspend fun getCoopJson(sessionId: String): String = """{"inputEpoch":1,"revision":1,"board":{"notes":[],"claims":[],"recentPeerActions":[]}}"""
    override suspend fun postCoopNoteJson(sessionId: String, text: String, author: String?): String = "{}"
    override suspend fun takeOverSessionJson(sessionId: String): String {
        takeOverSessions += sessionId
        return """{"ok":true,"controlMode":"human","inputEpoch":2}"""
    }
    override suspend fun listThreadsJson(hostId: String?, includeArchived: Boolean): String = threadsResponseJson
    override suspend fun createThreadJson(hostId: String, title: String?): String =
        """{"id":"thr-1","hostId":"$hostId","title":"${title ?: "New Thread"}","messages":[]}"""
    override suspend fun getThreadJson(threadId: String): String =
        """{"id":"$threadId","hostId":"h-1","title":"Thread","messages":[]}"""
    override suspend fun patchThreadJson(threadId: String, title: String?, archived: Boolean?): String = "{}"
    override suspend fun deleteThread(threadId: String) {}
    override suspend fun branchThreadJson(threadId: String, messageId: String, title: String?): String =
        """{"id":"thr-branch","hostId":"h-1","title":"${title ?: "Branch"}","parentThreadId":"$threadId","parentMessageId":"$messageId","messages":[]}"""
    override suspend fun sendThreadMessageJson(threadId: String, requestJson: String): String = """{"run":{"runId":"run-1"}}"""
    override suspend fun listPlaybooksJson(hostId: String?): String = playbooksResponseJson
    override suspend fun runPlaybookJson(playbookId: String, requestJson: String): String = """{"ok":true}"""
    override suspend fun listRunsJson(sessionId: String?, includeHistory: Boolean): String = """{"activeRuns":[],"history":[]}"""
    override suspend fun getRunJson(runId: String, includeScreenshots: Boolean): String = "{}"
    override suspend fun stopRunsJson(sessionId: String?, runId: String?, all: Boolean): String {
        if (all) stopAllCalls += 1
        return """{"ok":true,"runs":[]}"""
    }
    override suspend fun listApprovalsJson(): String = """{"count":0,"approvals":[]}"""
    override suspend fun resolveApproval(kind: CompanionApprovalKind, sessionId: String?, itemId: String, approved: Boolean) {
        resolvedApprovals += Triple(kind, itemId, approved)
    }
    override suspend fun logout() {}
    override fun close() {
        closed = true
    }
}

class FakeOpusDecoderHandle : OpusDecoderHandle {
    var decodedFrames = 0
    var plcFrames = 0
    var resets = 0
    var closed = false

    override fun decodeFrame(opusPayload: ByteArray): FloatArray {
        decodedFrames += 1
        return FloatArray(1920) { 0.15f }
    }

    override fun decodePlc(): FloatArray {
        plcFrames += 1
        return FloatArray(1920) { 0.05f }
    }

    override fun reset() {
        resets += 1
    }

    override fun close() {
        closed = true
    }
}

class FakeTerminalEmulatorHandle(
    private var termCols: Int = 96,
    private var termRows: Int = 28,
) : TerminalEmulatorHandle {
    private val buffer = StringBuilder()
    override fun feedBytes(bytes: ByteArray) {
        buffer.append(bytes.toString(Charsets.UTF_8))
    }
    override fun resize(cols: Int, rows: Int) {
        termCols = cols
        termRows = rows
    }
    override fun clearAll() {
        buffer.clear()
    }
    override fun snapshot(scrollOffsetFromBottom: Int): TerminalSnapshotInfo {
        val lines = buffer.toString().lines().map { line ->
            TerminalRowInfo(
                text = line,
                runs = listOf(TerminalStyleRunInfo(0, line.toByteArray(Charsets.UTF_8).size, 0xEDEDED, null, false, false, false, false)),
            )
        }
        return TerminalSnapshotInfo(termCols, termRows, "PowerShell", true, 0, 0, false, 0, lines.size, lines)
    }
    override fun extractPlainText(maxLines: Int): String = buffer.toString()
    override fun title(): String = "PowerShell"
    override fun cols(): Int = termCols
    override fun rows(): Int = termRows
    override fun altScreenActive(): Boolean = false
    override fun cursorVisible(): Boolean = true
    override fun scrollbackLen(): Int = 0
    override fun totalLines(): Int = buffer.toString().lines().size
    override fun close() {}
}

class FakeMobileCoreBridge : MobileCoreBridge {
    private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }

    @Serializable
    private data class MockBackupEnvelope(
        val passphrase: String,
        val includeHostSecrets: Boolean,
        val targets: List<SavedTarget>,
        val keyDeck: List<CustomShortcutButton>,
        val uiLanguage: String?,
    )

    var nextSessionHandle: FakeDesktopSessionHandle = FakeDesktopSessionHandle()
    var nextCompanionHandle: FakeCompanionClientHandle = FakeCompanionClientHandle()
    var lastOpusDecoder: FakeOpusDecoderHandle? = null
    var customTranslations: MutableMap<Pair<String, String>, String> = mutableMapOf()
    var customImageHashOverride: ((ByteArray) -> String)? = null

    override fun initCore(): String = "0.3.0-test"
    override fun coreVersion(): String = "0.3.0-test"

    override fun connectSession(
        options: SessionConnectOptions,
        callbacks: DesktopSessionCallbacks,
    ): DesktopSessionHandle = nextSessionHandle

    override suspend fun connectCompanion(config: CompanionConnectConfig): CompanionClientHandle =
        nextCompanionHandle

    override fun createOpusDecoder(): OpusDecoderHandle =
        FakeOpusDecoderHandle().also { lastOpusDecoder = it }

    override fun createTerminalEmulator(cols: Int, rows: Int): TerminalEmulatorHandle =
        FakeTerminalEmulatorHandle(cols, rows)

    override fun encodeTerminalKeystroke(
        key: String,
        keyChar: String?,
        ctrl: Boolean,
        alt: Boolean,
        shift: Boolean,
    ): ByteArray? = when {
        ctrl && key.equals("c", ignoreCase = true) -> byteArrayOf(0x03)
        key.equals("tab", ignoreCase = true) -> byteArrayOf(0x09)
        key.equals("escape", ignoreCase = true) -> byteArrayOf(0x1B)
        keyChar != null -> keyChar.toByteArray(Charsets.UTF_8)
        else -> null
    }

    override fun parseAnnexBAccessUnit(
        codec: ActiveVideoCodec,
        annexB: ByteArray,
    ): ParsedVideoAccessUnit {
        if (codec == ActiveVideoCodec.TILES) {
            throw CoreBridgeException(CoreBridgeException.Kind.INVALID_ARGUMENT, "Tiles are not Annex-B")
        }
        val hasSps = annexB.size >= 5 && (annexB[4].toInt() and 0x1F) == 7
        val hasIdr = annexB.any { (it.toInt() and 0x1F) == 5 } || (annexB.size >= 6 && ((annexB[4].toInt() shr 1) and 0x3F) == 19)
        return ParsedVideoAccessUnit(
            codec = codec,
            vps = emptyList(),
            sps = if (hasSps) listOf(byteArrayOf(0x67, 0x42)) else emptyList(),
            pps = if (hasSps) listOf(byteArrayOf(0x68, 0xCE.toByte())) else emptyList(),
            csd0 = if (hasSps) byteArrayOf(0, 0, 0, 1, 0x67, 0x42) else ByteArray(0),
            csd1 = if (hasSps && codec == ActiveVideoCodec.H264) byteArrayOf(0, 0, 0, 1, 0x68, 0xCE.toByte()) else ByteArray(0),
            avccSampleData = annexB,
            isIdr = hasIdr,
            hasParameterSets = hasSps,
            vclNalCount = 1,
            totalNalCount = if (hasSps) 3 else 1,
        )
    }

    override fun parseVersyxUri(raw: String): ParsedVersyxUri {
        val params = raw.substringAfter("?", "").split("&")
            .mapNotNull { kv ->
                val idx = kv.indexOf('=')
                if (idx <= 0) null else kv.substring(0, idx) to kv.substring(idx + 1)
            }.toMap()
        if (raw.startsWith("versyxdesk://companion?")) {
            val host = params["host"] ?: throw CoreBridgeException(CoreBridgeException.Kind.INVALID_ARGUMENT, "Missing host")
            val fp = params["fp"] ?: throw CoreBridgeException(CoreBridgeException.Kind.INVALID_ARGUMENT, "Missing fp")
            val token = params["token"] ?: throw CoreBridgeException(CoreBridgeException.Kind.INVALID_ARGUMENT, "Missing token")
            return ParsedVersyxUri.Companion(
                ParsedCompanionPairing(
                    host = host,
                    port = params["port"]?.toIntOrNull() ?: 4686,
                    fingerprint = fp,
                    token = token,
                    name = params["name"],
                    device = params["device"],
                    version = params["v"]?.toIntOrNull() ?: 1,
                    tunnelSsh = params["tunnel"] == "ssh",
                ),
            )
        }
        if (!raw.startsWith("versyxdesk://pair?")) {
            throw CoreBridgeException(CoreBridgeException.Kind.INVALID_ARGUMENT, "Unsupported URI")
        }
        val host = params["host"] ?: throw CoreBridgeException(CoreBridgeException.Kind.INVALID_ARGUMENT, "Missing host")
        val port = params["port"]?.toIntOrNull() ?: 4685
        val role = when (params["role"]?.lowercase()) {
            "owner" -> TokenRoleKind.OWNER
            "guest", "support_guest" -> TokenRoleKind.SUPPORT_GUEST
            "view_only" -> TokenRoleKind.VIEW_ONLY
            else -> null
        }
        return ParsedVersyxUri.Host(
            ParsedHostPairing(
                host = host,
                port = port,
                name = params["name"],
                token = params["token"],
                fingerprint = params["fp"],
                role = role,
                expiresAtUnix = params["exp"]?.toLongOrNull(),
            ),
        )
    }

    override fun normalizeCertFingerprint(raw: String): String {
        val hex = raw.replace(":", "").replace(" ", "").lowercase()
        if (hex.length != 64 || !hex.all { it in '0'..'9' || it in 'a'..'f' }) {
            throw CoreBridgeException(CoreBridgeException.Kind.INVALID_ARGUMENT, "Invalid SHA-256 fingerprint")
        }
        return hex
    }

    override fun hashClipboardImageRgbaSha256(pngBytes: ByteArray): String {
        customImageHashOverride?.let { return it(pngBytes) }
        val digest = MessageDigest.getInstance("SHA-256").digest(pngBytes)
        return digest.joinToString("") { "%02x".format(it) }
    }

    override fun sendWakeOnLan(macAddress: String, broadcastOverride: String?): WolDispatchResult =
        WolDispatchResult(macAddress = macAddress.uppercase(), broadcastTargets = listOf(broadcastOverride ?: "255.255.255.255"))

    override suspend fun discoverNearbyHosts(timeoutMs: Long): List<DiscoveredTarget> = emptyList()

    override suspend fun probeSshHostKey(jumpHost: String, jumpPort: Int, timeoutMs: Long): SshProbeResult =
        SshProbeResult(jumpHost, jumpPort, "ssh-ed25519", "SHA256:demoTestFingerprintValue0123456789ABCDEF")

    override suspend fun probeHostsReachability(
        targets: List<SavedTarget>,
        timeoutMs: Long?,
    ): List<HostReachabilityInfo> = targets.map { t ->
        HostReachabilityInfo(
            hostId = t.id,
            state = if (!t.macAddress.isNullOrBlank()) HostReachabilityState.SLEEPING else HostReachabilityState.ONLINE,
            latencyMs = if (t.macAddress.isNullOrBlank()) 4 else null,
            checkedAtMs = 1_700_000_000_000L,
        )
    }

    override fun decryptBackupArchive(rawBytes: ByteArray, passphrase: String): BackupImportData {
        val env = runCatching {
            json.decodeFromString(MockBackupEnvelope.serializer(), rawBytes.toString(Charsets.UTF_8))
        }.getOrElse {
            throw CoreBridgeException(CoreBridgeException.Kind.BACKUP, "Corrupted archive")
        }
        if (env.passphrase != passphrase) {
            throw CoreBridgeException(CoreBridgeException.Kind.BACKUP, "Wrong passphrase")
        }
        return BackupImportData(
            createdAt = "2026-12-29T00:00:00Z",
            appVersion = "0.3.0",
            hostsCount = env.targets.size,
            hostsWithSecrets = env.targets.count { it.hasSecrets() },
            playbooksCount = 0,
            includesHostSecrets = env.includeHostSecrets,
            skippedSandboxHosts = 0,
            targets = env.targets,
            keyDeck = env.keyDeck,
            uiLanguage = env.uiLanguage,
        )
    }

    override fun createEncryptedBackupArchive(
        includeHostSecrets: Boolean,
        targets: List<SavedTarget>,
        keyDeck: List<CustomShortcutButton>,
        uiLanguage: String?,
        passphrase: String,
    ): ByteArray {
        if (passphrase.length < 12) {
            throw CoreBridgeException(CoreBridgeException.Kind.BACKUP, "Passphrase too short")
        }
        val cleanTargets = if (includeHostSecrets) {
            targets
        } else {
            targets.map { it.copy(password = null, sshTunnel = it.sshTunnel?.copy(password = null, privateKeyPem = null, keyPassphrase = null)) }
        }
        return json.encodeToString(
            MockBackupEnvelope.serializer(),
            MockBackupEnvelope(passphrase, includeHostSecrets, cleanTargets, keyDeck, uiLanguage),
        ).toByteArray(Charsets.UTF_8)
    }

    override fun defaultMobileKeyDeck(): List<CustomShortcutButton> = listOf(
        CustomShortcutButton("copy", "Copy", listOf("ctrl", "c")),
        CustomShortcutButton("paste", "Paste", listOf("ctrl", "v")),
        CustomShortcutButton("undo", "Undo", listOf("ctrl", "z")),
        CustomShortcutButton("alttab", "Alt+Tab", listOf("alt", "tab")),
        CustomShortcutButton("wind", "Desktop", listOf("win", "d")),
        CustomShortcutButton("cad", "Ctrl+Alt+Del", listOf("ctrl", "alt", "delete")),
    )

    override fun validateKeyDeckEntry(entry: CustomShortcutButton): CustomShortcutButton = entry

    override fun defaultKeymapPresets(): List<KeymapProfile> = listOf(
        KeymapProfile(
            schemaVersion = 1,
            id = "preset-fps-shooter",
            name = "FPS / Shooter",
            description = "WASD + Touch-Look + LMB/RMB",
            controls = listOf(
                KeymapControl("wasd", 0.18f, 0.72f, 0.25f, 0.65f, KeymapControlKind.WasdPad()),
                KeymapControl("look", 0.72f, 0.50f, 0.25f, 0.40f, KeymapControlKind.TouchLookPad()),
                KeymapControl("fire", 0.85f, 0.72f, 0.12f, 0.75f, KeymapControlKind.KeyButton("FIRE", KeymapButtonShape.CIRCLE, KeymapAction.MouseButton(0x01))),
            ),
        ),
        KeymapProfile(
            schemaVersion = 1,
            id = "preset-action-rpg",
            name = "Action / RPG",
            description = "Virtual Xbox 360 Controller",
            controls = listOf(
                KeymapControl("lstick", 0.18f, 0.72f, 0.24f, 0.65f, KeymapControlKind.AnalogStick(KeymapStickSide.LEFT)),
                KeymapControl("btn-a", 0.84f, 0.78f, 0.11f, 0.75f, KeymapControlKind.KeyButton("A", KeymapButtonShape.CIRCLE, KeymapAction.GamepadButton(0x1000))),
            ),
        ),
        KeymapProfile(
            schemaVersion = 1,
            id = "preset-3d-cad",
            name = "3D / CAD / Blender",
            description = "Radial shortcuts + modifiers",
            controls = listOf(
                KeymapControl(
                    "radial-tools",
                    0.82f,
                    0.60f,
                    0.13f,
                    0.72f,
                    KeymapControlKind.RadialMenu(
                        label = "TOOLS",
                        slices = listOf(
                            KeymapRadialSlice("Undo", KeymapAction.KeyChord(listOf("ctrl", "z"))),
                            KeymapRadialSlice("Save", KeymapAction.KeyChord(listOf("ctrl", "s"))),
                            KeymapRadialSlice("Grab", KeymapAction.KeyChord(listOf("g"))),
                            KeymapRadialSlice("Scale", KeymapAction.KeyChord(listOf("s"))),
                        ),
                    ),
                ),
            ),
        ),
    )

    override fun validateKeymapProfile(profile: KeymapProfile): KeymapProfile {
        if (profile.controls.size > 48) {
            throw CoreBridgeException(CoreBridgeException.Kind.INVALID_ARGUMENT, "Too many controls")
        }
        return profile
    }

    override fun importKeymapProfileJson(json: String): KeymapProfile =
        runCatching { this.json.decodeFromString(KeymapProfile.serializer(), json) }
            .getOrElse { throw CoreBridgeException(CoreBridgeException.Kind.INVALID_ARGUMENT, "Invalid keymap JSON") }

    override fun exportKeymapProfileJson(profile: KeymapProfile): String =
        this.json.encodeToString(KeymapProfile.serializer(), profile)

    override fun computeViewportLayout(
        viewportW: Float,
        viewportH: Float,
        desktopW: Int,
        desktopH: Int,
        scaleMode: ViewportScaleMode,
        zoom: Float,
        panX: Float,
        panY: Float,
        bottomInsetH: Float,
    ): ViewportLayoutRect {
        val vw = viewportW.coerceAtLeast(1f)
        val vh = viewportH.coerceAtLeast(1f)
        val dw = desktopW.coerceAtLeast(1).toFloat()
        val dh = desktopH.coerceAtLeast(1).toFloat()
        val base = when (scaleMode) {
            ViewportScaleMode.FIT -> min(vw / dw, vh / dh)
            ViewportScaleMode.FILL -> max(vw / dw, vh / dh)
            ViewportScaleMode.ONE_TO_ONE -> 1f
        }
        val z = zoom.coerceIn(if (scaleMode == ViewportScaleMode.ONE_TO_ONE) 0.25f else 1f, 8f)
        val eff = base * z
        val rw = dw * eff
        val rh = dh * eff
        val baseOffX = (vw - rw) * 0.5f
        val baseOffY = (vh - rh) * 0.5f
        return ViewportLayoutRect(
            viewportW = vw,
            viewportH = vh,
            desktopW = desktopW.coerceAtLeast(1),
            desktopH = desktopH.coerceAtLeast(1),
            scaleMode = scaleMode,
            baseScale = base,
            zoom = z,
            effectiveScale = eff,
            renderedW = rw,
            renderedH = rh,
            offsetX = baseOffX + panX,
            offsetY = baseOffY + panY,
            panX = panX,
            panY = panY,
            bottomInsetH = bottomInsetH,
        )
    }

    override fun applyPinchZoom(
        layout: ViewportLayoutRect,
        targetZoom: Float,
        focusX: Float,
        focusY: Float,
    ): ViewportTransformState = ViewportTransformState(
        zoom = targetZoom.coerceIn(1f, 8f),
        panX = layout.panX,
        panY = layout.panY,
    )

    override fun viewportPointToDesktop(
        viewX: Float,
        viewY: Float,
        layout: ViewportLayoutRect,
    ): DesktopCoordinate {
        val dx = ((viewX - layout.offsetX) / layout.effectiveScale).roundToInt()
        val dy = ((viewY - layout.offsetY) / layout.effectiveScale).roundToInt()
        val inBounds = dx in 0 until layout.desktopW && dy in 0 until layout.desktopH
        return DesktopCoordinate(
            x = dx.coerceIn(0, layout.desktopW - 1),
            y = dy.coerceIn(0, layout.desktopH - 1),
            inBounds = inBounds,
        )
    }

    override fun computeKeyboardSafePan(
        viewportW: Float,
        viewportH: Float,
        keyboardInsetH: Float,
        toolbarH: Float,
        cursorDesktopX: Int,
        cursorDesktopY: Int,
        layout: ViewportLayoutRect,
    ): ViewportTransformState {
        val visibleBottom = viewportH - keyboardInsetH - toolbarH - 24f
        val cursorViewY = layout.offsetY + cursorDesktopY * layout.effectiveScale
        val deltaY = if (cursorViewY > visibleBottom) -(cursorViewY - visibleBottom) else 0f
        return ViewportTransformState(layout.zoom, layout.panX, layout.panY + deltaY)
    }

    override fun i18nT(localeBcp47: String, key: String): String? =
        customTranslations[localeBcp47 to key]

    override fun i18nTFmt(localeBcp47: String, key: String, args: Map<String, String>): String? {
        var raw = customTranslations[localeBcp47 to key] ?: return null
        args.forEach { (k, v) -> raw = raw.replace("{$k}", v) }
        return raw
    }

    override fun i18nTPlural(localeBcp47: String, key: String, count: Long, args: Map<String, String>): String? {
        var raw = customTranslations[localeBcp47 to key] ?: return null
        raw = raw.replace("{count}", count.toString())
        args.forEach { (k, v) -> raw = raw.replace("{$k}", v) }
        return raw
    }

    override fun i18nSupportedLocales(uiLocaleBcp47: String): List<LocaleChoice> = L10n.FALLBACK_LOCALES

    override fun i18nResolveOsLocale(osTag: String): String {
        val lower = osTag.lowercase()
        return L10n.FALLBACK_LOCALES.firstOrNull { lower == it.bcp47.lowercase() || lower.startsWith("${it.bcp47.lowercase()}-") }?.bcp47
            ?: when {
                lower.startsWith("pt") -> "pt-BR"
                lower.startsWith("zh") -> "zh-CN"
                else -> "en"
            }
    }

    override fun i18nSystemDefaultLabel(uiLocaleBcp47: String, detectedOsBcp47: String): String =
        "System Default ($detectedOsBcp47)"
}
