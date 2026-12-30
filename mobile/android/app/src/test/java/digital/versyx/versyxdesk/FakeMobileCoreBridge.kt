package digital.versyx.versyxdesk

import digital.versyx.versyxdesk.core.ActiveVideoCodec
import digital.versyx.versyxdesk.core.BackupImportData
import digital.versyx.versyxdesk.core.CoreBridgeException
import digital.versyx.versyxdesk.core.CustomShortcutButton
import digital.versyx.versyxdesk.core.DesktopCoordinate
import digital.versyx.versyxdesk.core.DesktopSessionCallbacks
import digital.versyx.versyxdesk.core.DesktopSessionHandle
import digital.versyx.versyxdesk.core.DiscoveredTarget
import digital.versyx.versyxdesk.core.HostReachabilityInfo
import digital.versyx.versyxdesk.core.HostReachabilityState
import digital.versyx.versyxdesk.core.LocaleChoice
import digital.versyx.versyxdesk.core.MobileCoreBridge
import digital.versyx.versyxdesk.core.OpusDecoderHandle
import digital.versyx.versyxdesk.core.ParsedHostPairing
import digital.versyx.versyxdesk.core.ParsedVersyxUri
import digital.versyx.versyxdesk.core.ParsedVideoAccessUnit
import digital.versyx.versyxdesk.core.RemoteTouchContact
import digital.versyx.versyxdesk.core.SavedTarget
import digital.versyx.versyxdesk.core.SessionConnectOptions
import digital.versyx.versyxdesk.core.SshProbeResult
import digital.versyx.versyxdesk.core.TokenRoleKind
import digital.versyx.versyxdesk.core.VideoCodecPreference
import digital.versyx.versyxdesk.core.VideoCodecSettings
import digital.versyx.versyxdesk.core.ViewportLayoutRect
import digital.versyx.versyxdesk.core.ViewportScaleMode
import digital.versyx.versyxdesk.core.ViewportTransformState
import digital.versyx.versyxdesk.core.WolDispatchResult
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

class FakeDesktopSessionHandle(
    var allowRelativeMouse: Boolean = true,
) : DesktopSessionHandle {
    data class MouseCall(val x: Int, val y: Int, val buttonMask: Int)
    data class RelMouseCall(val dx: Int, val dy: Int, val buttonMask: Int, val deltaY: Short, val deltaX: Short)
    data class WheelCall(val x: Int, val y: Int, val buttonMask: Int, val deltaY: Short, val deltaX: Short)
    data class KeyCall(val keyName: String, val pressed: Boolean)

    val mouseCalls = mutableListOf<MouseCall>()
    val relativeMouseCalls = mutableListOf<RelMouseCall>()
    val wheelCalls = mutableListOf<WheelCall>()
    val touchBatches = mutableListOf<Pair<Int, List<RemoteTouchContact>>>()
    val keyCalls = mutableListOf<KeyCall>()
    val typedTexts = mutableListOf<String>()
    val hotkeys = mutableListOf<List<String>>()
    var keyframeRequests = 0
    var decodeOkCount = 0
    var decodeErrorCount = 0
    var networkChangedCount = 0
    var disconnected = false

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

    override fun sendClipboardText(text: String) {}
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
        return if (decodeErrorCount >= 5) {
            VideoCodecPreference.H264
        } else {
            VideoCodecPreference.AUTO
        }
    }

    override fun close() {
        disconnected = true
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

class FakeMobileCoreBridge : MobileCoreBridge {
    private val json = Json { ignoreUnknownKeys = true }

    @Serializable
    private data class MockBackupEnvelope(
        val passphrase: String,
        val includeHostSecrets: Boolean,
        val targets: List<SavedTarget>,
        val keyDeck: List<CustomShortcutButton>,
        val uiLanguage: String?,
    )

    var nextSessionHandle: FakeDesktopSessionHandle = FakeDesktopSessionHandle()
    var lastOpusDecoder: FakeOpusDecoderHandle? = null

    override fun initCore(): String = "0.2.1-test"
    override fun coreVersion(): String = "0.2.1-test"

    override fun connectSession(
        options: SessionConnectOptions,
        callbacks: DesktopSessionCallbacks,
    ): DesktopSessionHandle = nextSessionHandle

    override fun createOpusDecoder(): OpusDecoderHandle =
        FakeOpusDecoderHandle().also { lastOpusDecoder = it }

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
        if (!raw.startsWith("versyxdesk://pair?")) {
            throw CoreBridgeException(CoreBridgeException.Kind.INVALID_ARGUMENT, "Unsupported URI")
        }
        val params = raw.substringAfter("?").split("&")
            .mapNotNull { kv ->
                val idx = kv.indexOf('=')
                if (idx <= 0) null else kv.substring(0, idx) to kv.substring(idx + 1)
            }.toMap()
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
            appVersion = "0.2.1",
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

    override fun i18nT(localeBcp47: String, key: String): String? = null
    override fun i18nTFmt(localeBcp47: String, key: String, args: Map<String, String>): String? = null
    override fun i18nTPlural(localeBcp47: String, key: String, count: Long, args: Map<String, String>): String? = null
    override fun i18nSupportedLocales(uiLocaleBcp47: String): List<LocaleChoice> = emptyList()
    override fun i18nResolveOsLocale(osTag: String): String = "en"
}
