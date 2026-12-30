package digital.versyx.versyxdesk.core

import uniffi.versyxdesk_mobile_core.MobileActiveTransport
import uniffi.versyxdesk_mobile_core.MobileActiveVideoCodec
import uniffi.versyxdesk_mobile_core.MobileAnnotationStatus
import uniffi.versyxdesk_mobile_core.MobileAudioPacket
import uniffi.versyxdesk_mobile_core.MobileAudioStatus
import uniffi.versyxdesk_mobile_core.MobileBackupExportRequest
import uniffi.versyxdesk_mobile_core.MobileBackupHostEntry
import uniffi.versyxdesk_mobile_core.MobileCursorShape
import uniffi.versyxdesk_mobile_core.MobileDesktopSession
import uniffi.versyxdesk_mobile_core.MobileDiscoverySource
import uniffi.versyxdesk_mobile_core.MobileDisplayModeResponse
import uniffi.versyxdesk_mobile_core.MobileException
import uniffi.versyxdesk_mobile_core.MobileFileTransferAck
import uniffi.versyxdesk_mobile_core.MobileGamepadStatus
import uniffi.versyxdesk_mobile_core.MobileHdrToneMap
import uniffi.versyxdesk_mobile_core.MobileHostConfig
import uniffi.versyxdesk_mobile_core.MobileHostReachabilityState
import uniffi.versyxdesk_mobile_core.MobileKeyValueArg
import uniffi.versyxdesk_mobile_core.MobileMonitorInfo
import uniffi.versyxdesk_mobile_core.MobileOpusDecoder
import uniffi.versyxdesk_mobile_core.MobilePrivacyCurtainStatus
import uniffi.versyxdesk_mobile_core.MobileProtocol
import uniffi.versyxdesk_mobile_core.MobileRdpSecurity
import uniffi.versyxdesk_mobile_core.MobileReachabilityTarget
import uniffi.versyxdesk_mobile_core.MobileRgbaFrame
import uniffi.versyxdesk_mobile_core.MobileSessionCapabilities
import uniffi.versyxdesk_mobile_core.MobileSessionObserver
import uniffi.versyxdesk_mobile_core.MobileSessionState
import uniffi.versyxdesk_mobile_core.MobileShellEvent
import uniffi.versyxdesk_mobile_core.MobileShortcutButton
import uniffi.versyxdesk_mobile_core.MobileSshAuthMethod
import uniffi.versyxdesk_mobile_core.MobileSshTunnelConfig
import uniffi.versyxdesk_mobile_core.MobileSupportChatMessage
import uniffi.versyxdesk_mobile_core.MobileTelemetry
import uniffi.versyxdesk_mobile_core.MobileTileOverlay
import uniffi.versyxdesk_mobile_core.MobileTokenRole
import uniffi.versyxdesk_mobile_core.MobileTouchContact
import uniffi.versyxdesk_mobile_core.MobileTouchPhase
import uniffi.versyxdesk_mobile_core.MobileTransportMode
import uniffi.versyxdesk_mobile_core.MobileVersyxUri
import uniffi.versyxdesk_mobile_core.MobileVideoCodecConfig
import uniffi.versyxdesk_mobile_core.MobileVideoCodecMode
import uniffi.versyxdesk_mobile_core.MobileVideoCodecStatus
import uniffi.versyxdesk_mobile_core.MobileVideoFrame
import uniffi.versyxdesk_mobile_core.MobileViewportLayout
import uniffi.versyxdesk_mobile_core.MobileViewportScaleMode
import uniffi.versyxdesk_mobile_core.applyPinchZoom as uniffiApplyPinchZoom
import uniffi.versyxdesk_mobile_core.computeKeyboardSafePan as uniffiComputeKeyboardSafePan
import uniffi.versyxdesk_mobile_core.computeViewportLayout as uniffiComputeViewportLayout
import uniffi.versyxdesk_mobile_core.createEncryptedBackupArchive as uniffiCreateEncryptedBackupArchive
import uniffi.versyxdesk_mobile_core.decryptBackupArchive as uniffiDecryptBackupArchive
import uniffi.versyxdesk_mobile_core.defaultMobileKeyDeck as uniffiDefaultMobileKeyDeck
import uniffi.versyxdesk_mobile_core.discoverNearbyHosts as uniffiDiscoverNearbyHosts
import uniffi.versyxdesk_mobile_core.i18nResolveOsLocale as uniffiI18nResolveOsLocale
import uniffi.versyxdesk_mobile_core.i18nSupportedLocales as uniffiI18nSupportedLocales
import uniffi.versyxdesk_mobile_core.i18nT as uniffiI18nT
import uniffi.versyxdesk_mobile_core.i18nTFmt as uniffiI18nTFmt
import uniffi.versyxdesk_mobile_core.i18nTPlural as uniffiI18nTPlural
import uniffi.versyxdesk_mobile_core.initMobileCore as uniffiInitMobileCore
import uniffi.versyxdesk_mobile_core.mobileCoreVersion as uniffiMobileCoreVersion
import uniffi.versyxdesk_mobile_core.normalizeCertFingerprint as uniffiNormalizeCertFingerprint
import uniffi.versyxdesk_mobile_core.parseAnnexBAccessUnit as uniffiParseAnnexBAccessUnit
import uniffi.versyxdesk_mobile_core.parseVersyxUri as uniffiParseVersyxUri
import uniffi.versyxdesk_mobile_core.probeHostsReachability as uniffiProbeHostsReachability
import uniffi.versyxdesk_mobile_core.probeSshHostKey as uniffiProbeSshHostKey
import uniffi.versyxdesk_mobile_core.sendWakeOnLan as uniffiSendWakeOnLan
import uniffi.versyxdesk_mobile_core.validateKeyDeckEntry as uniffiValidateKeyDeckEntry
import uniffi.versyxdesk_mobile_core.viewportPointToDesktop as uniffiViewportPointToDesktop

/**
 * Production implementation of [MobileCoreBridge] calling directly into the UniFFI `0.29.5`
 * generated Kotlin bindings (`uniffi.versyxdesk_mobile_core`) backed by `libversyxdesk_mobile_core.so`.
 */
class UniFfiMobileCoreBridge : MobileCoreBridge {

    override fun initCore(): String = uniffiInitMobileCore()

    override fun coreVersion(): String = uniffiMobileCoreVersion()

    override fun connectSession(
        options: SessionConnectOptions,
        callbacks: DesktopSessionCallbacks,
    ): DesktopSessionHandle = wrapErrors {
        val observer = object : MobileSessionObserver {
            override fun onStateChanged(state: MobileSessionState) {
                callbacks.onStateChanged(state.toDomain())
            }

            override fun onReady(caps: MobileSessionCapabilities) {
                callbacks.onReady(caps.toDomain())
            }

            override fun onVideoFrame(frame: MobileVideoFrame) {
                callbacks.onVideoFrame(
                    EncodedVideoFrame(
                        monitorIndex = frame.monitorIndex.toInt(),
                        codec = frame.codec.toDomain(),
                        width = frame.width.toInt(),
                        height = frame.height.toInt(),
                        seq = frame.seq.toLong(),
                        isKeyframe = frame.isKeyframe,
                        bitrateKbps = frame.bitrateKbps.toInt(),
                        annexB = frame.annexB,
                    ),
                )
            }

            override fun onTileOverlay(overlay: MobileTileOverlay) {
                callbacks.onTileOverlay(
                    TileOverlayFrame(
                        monitorIndex = overlay.monitorIndex.toInt(),
                        frameWidth = overlay.frameWidth.toInt(),
                        frameHeight = overlay.frameHeight.toInt(),
                        seq = overlay.seq.toLong(),
                        isFullFrame = overlay.isFullFrame,
                        moves = overlay.moves.map { m ->
                            MoveRectPatch(
                                srcX = m.srcX,
                                srcY = m.srcY,
                                dstX = m.dstX,
                                dstY = m.dstY,
                                width = m.width.toInt(),
                                height = m.height.toInt(),
                            )
                        },
                        tiles = overlay.tiles.map { t ->
                            DirtyTilePatch(
                                x = t.x.toInt(),
                                y = t.y.toInt(),
                                width = t.width.toInt(),
                                height = t.height.toInt(),
                                rgba = t.rgba,
                            )
                        },
                    ),
                )
            }

            override fun onRgbaFrame(frame: MobileRgbaFrame) {
                callbacks.onRgbaFrame(
                    RgbaDesktopFrame(
                        monitorIndex = frame.monitorIndex.toInt(),
                        width = frame.width.toInt(),
                        height = frame.height.toInt(),
                        seq = frame.seq.toLong(),
                        rgba = frame.rgba,
                    ),
                )
            }

            override fun onCursorShape(cursor: MobileCursorShape) {
                callbacks.onCursorShape(
                    RemoteCursorInfo(
                        shapeId = cursor.shapeId.toLong(),
                        visible = cursor.visible,
                        standardKind = cursor.standardKind,
                        width = cursor.width.toInt(),
                        height = cursor.height.toInt(),
                        hotspotX = cursor.hotspotX.toInt(),
                        hotspotY = cursor.hotspotY.toInt(),
                        rgba = cursor.rgba,
                    ),
                )
            }

            override fun onAudioPacket(packet: MobileAudioPacket) {
                when (packet) {
                    is MobileAudioPacket.Opus -> callbacks.onAudioPacket(
                        IncomingAudioPacket.Opus(
                            seq = packet.seq.toLong(),
                            payload = packet.payload,
                        ),
                    )
                    is MobileAudioPacket.PcmStereo48k -> callbacks.onAudioPacket(
                        IncomingAudioPacket.PcmStereo48k(
                            seq = packet.seq.toLong(),
                            samples = packet.samples.toFloatArray(),
                        ),
                    )
                }
            }

            override fun onAudioStatus(status: MobileAudioStatus) {
                callbacks.onAudioStatus(
                    AudioStatusInfo(
                        supported = status.supported,
                        allowed = status.allowed,
                        active = status.active,
                        message = status.message,
                    ),
                )
            }

            override fun onMonitorsChanged(
                monitors: List<MobileMonitorInfo>,
                activeMonitor: UInt,
                width: UInt,
                height: UInt,
            ) {
                callbacks.onMonitorsChanged(
                    monitors = monitors.map { it.toDomain() },
                    activeMonitor = activeMonitor.toInt(),
                    width = width.toInt(),
                    height = height.toInt(),
                )
            }

            override fun onClipboardText(text: String) {
                callbacks.onClipboardText(text)
            }

            override fun onClipboardImage(pngBytes: ByteArray, width: UInt, height: UInt) {
                // Reserved for Milestone 27 mobile clipboard image sync sheet.
            }

            override fun onTelemetry(telemetry: MobileTelemetry) {
                callbacks.onTelemetry(
                    SessionTelemetryInfo(
                        rttMs = telemetry.rttMs?.toInt(),
                        fps = telemetry.fps,
                        rxBytesPerSec = telemetry.rxBytesPerSec.toLong(),
                        audioBytesPerSec = telemetry.audioBytesPerSec.toLong(),
                        hostCpuPercent = telemetry.hostCpuPercent,
                        hostRamPercent = telemetry.hostRamPercent,
                        quicLostPackets = telemetry.quicLostPackets?.toLong(),
                        quicCwndBytes = telemetry.quicCwndBytes?.toLong(),
                    ),
                )
            }

            override fun onVideoCodecStatus(status: MobileVideoCodecStatus) {
                callbacks.onVideoCodecStatus(
                    VideoCodecStatusInfo(
                        activeCodec = status.activeCodec.toDomain(),
                        hardwareAccelerated = status.hardwareAccelerated,
                        encoderName = status.encoderName,
                        targetBitrateKbps = status.targetBitrateKbps.toInt(),
                        losslessTextRefinement = status.losslessTextRefinement,
                        h264Supported = status.h264Supported,
                        hevcSupported = status.hevcSupported,
                        hdrActive = status.hdrActive,
                        lowBandwidthProfile = status.lowBandwidthProfile,
                        effectiveFps = status.effectiveFps.toInt(),
                    ),
                )
            }

            override fun onGamepadStatus(status: MobileGamepadStatus) {}
            override fun onPrivacyCurtainStatus(status: MobilePrivacyCurtainStatus) {}
            override fun onAnnotationStatus(status: MobileAnnotationStatus) {}
            override fun onSupportChat(message: MobileSupportChatMessage) {}
            override fun onShellEvent(event: MobileShellEvent) {}
            override fun onFileTransferAck(ack: MobileFileTransferAck) {}
            override fun onDisplayModeUpdate(response: MobileDisplayModeResponse) {}

            override fun onError(message: String) {
                callbacks.onError(message)
            }
        }

        val session = MobileDesktopSession.connect(options.toUniFfi(), observer)
        UniFfiDesktopSessionHandle(session)
    }

    override fun createOpusDecoder(): OpusDecoderHandle = wrapErrors {
        val decoder = MobileOpusDecoder()
        object : OpusDecoderHandle {
            override fun decodeFrame(opusPayload: ByteArray): FloatArray = wrapErrors {
                decoder.decodeFrame(opusPayload).toFloatArray()
            }

            override fun decodePlc(): FloatArray = wrapErrors {
                decoder.decodePlc().toFloatArray()
            }

            override fun reset() = wrapErrors {
                decoder.reset()
            }

            override fun close() {
                decoder.close()
            }
        }
    }

    override fun parseAnnexBAccessUnit(
        codec: ActiveVideoCodec,
        annexB: ByteArray,
    ): ParsedVideoAccessUnit = wrapErrors {
        val parsed = uniffiParseAnnexBAccessUnit(codec.toUniFfi(), annexB)
        ParsedVideoAccessUnit(
            codec = parsed.codec.toDomain(),
            vps = parsed.vps,
            sps = parsed.sps,
            pps = parsed.pps,
            csd0 = parsed.csd0,
            csd1 = parsed.csd1,
            avccSampleData = parsed.avccSampleData,
            isIdr = parsed.isIdr,
            hasParameterSets = parsed.hasParameterSets,
            vclNalCount = parsed.vclNalCount.toInt(),
            totalNalCount = parsed.totalNalCount.toInt(),
        )
    }

    override fun parseVersyxUri(raw: String): ParsedVersyxUri = wrapErrors {
        when (val parsed = uniffiParseVersyxUri(raw)) {
            is MobileVersyxUri.Host -> ParsedVersyxUri.Host(
                ParsedHostPairing(
                    host = parsed.uri.host,
                    port = parsed.uri.port.toInt(),
                    name = parsed.uri.name,
                    token = parsed.uri.token,
                    fingerprint = parsed.uri.fingerprint,
                    role = parsed.uri.role?.toDomain(),
                    expiresAtUnix = parsed.uri.expiresAtUnix,
                ),
            )
            is MobileVersyxUri.Companion -> ParsedVersyxUri.Companion(
                ParsedCompanionPairing(
                    host = parsed.uri.host,
                    port = parsed.uri.port.toInt(),
                    fingerprint = parsed.uri.fingerprint,
                    token = parsed.uri.token,
                    name = parsed.uri.name,
                    device = parsed.uri.device,
                    version = parsed.uri.version.toInt(),
                    tunnelSsh = parsed.uri.tunnelSsh,
                ),
            )
        }
    }

    override fun normalizeCertFingerprint(raw: String): String = wrapErrors {
        uniffiNormalizeCertFingerprint(raw)
    }

    override fun sendWakeOnLan(
        macAddress: String,
        broadcastOverride: String?,
    ): WolDispatchResult = wrapErrors {
        val res = uniffiSendWakeOnLan(macAddress, broadcastOverride)
        WolDispatchResult(
            macAddress = res.macAddress,
            broadcastTargets = res.broadcastTargets,
        )
    }

    override suspend fun discoverNearbyHosts(timeoutMs: Long): List<DiscoveredTarget> =
        uniffiDiscoverNearbyHosts(timeoutMs.coerceAtLeast(300L).toULong()).map { h ->
            DiscoveredTarget(
                source = when (h.source) {
                    MobileDiscoverySource.LAN -> DiscoveryKind.LAN
                    MobileDiscoverySource.TAILSCALE -> DiscoveryKind.TAILSCALE
                },
                name = h.name,
                hostname = h.hostname,
                ip = h.ip,
                port = h.port.toInt(),
                hostVersion = h.hostVersion,
                certFpPrefix = h.certFpPrefix,
                quicEnabled = h.quicEnabled,
                online = h.online,
                hostReady = h.hostReady,
            )
        }

    override suspend fun probeSshHostKey(
        jumpHost: String,
        jumpPort: Int,
        timeoutMs: Long,
    ): SshProbeResult = wrapErrorsSuspend {
        val probe = uniffiProbeSshHostKey(
            jumpHost = jumpHost,
            jumpPort = jumpPort.coerceIn(1, 65535).toUShort(),
            timeoutMs = timeoutMs.coerceAtLeast(500L).toULong(),
        )
        SshProbeResult(
            jumpHost = probe.jumpHost,
            jumpPort = probe.jumpPort.toInt(),
            algorithm = probe.algorithm,
            fingerprintSha256 = probe.fingerprintSha256,
        )
    }

    override suspend fun probeHostsReachability(
        targets: List<SavedTarget>,
        timeoutMs: Long?,
    ): List<HostReachabilityInfo> {
        val reqTargets = targets.map { t ->
            MobileReachabilityTarget(
                hostId = t.id,
                hostname = t.hostname,
                port = t.port.coerceIn(1, 65535).toUShort(),
                hasWolMac = !t.macAddress.isNullOrBlank(),
                sshJumpHost = t.sshTunnel?.takeIf { it.enabled }?.jumpHost?.takeIf { it.isNotBlank() },
                sshJumpPort = t.sshTunnel?.takeIf { it.enabled }?.jumpPort?.coerceIn(1, 65535)?.toUShort(),
            )
        }
        return uniffiProbeHostsReachability(
            targets = reqTargets,
            timeoutMs = timeoutMs?.coerceAtLeast(100L)?.toULong(),
        ).map { r ->
            HostReachabilityInfo(
                hostId = r.hostId,
                state = when (r.state) {
                    MobileHostReachabilityState.UNKNOWN -> HostReachabilityState.UNKNOWN
                    MobileHostReachabilityState.ONLINE -> HostReachabilityState.ONLINE
                    MobileHostReachabilityState.SLEEPING -> HostReachabilityState.SLEEPING
                    MobileHostReachabilityState.OFFLINE -> HostReachabilityState.OFFLINE
                },
                latencyMs = r.latencyMs?.toInt(),
                checkedAtMs = r.checkedAtMs,
            )
        }
    }

    override fun decryptBackupArchive(rawBytes: ByteArray, passphrase: String): BackupImportData =
        wrapErrors {
            val imp = uniffiDecryptBackupArchive(rawBytes, passphrase)
            BackupImportData(
                createdAt = imp.createdAt,
                appVersion = imp.appVersion,
                hostsCount = imp.hostsCount.toInt(),
                hostsWithSecrets = imp.hostsWithSecrets.toInt(),
                playbooksCount = imp.playbooksCount.toInt(),
                includesHostSecrets = imp.includesHostSecrets,
                skippedSandboxHosts = imp.skippedSandboxHosts.toInt(),
                targets = imp.hosts.map { it.toDomain() },
                keyDeck = imp.keyDeck.map { b ->
                    CustomShortcutButton(
                        id = b.id,
                        label = b.label,
                        keys = b.keys,
                        description = b.description,
                    )
                },
                uiLanguage = imp.uiLanguage,
            )
        }

    override fun createEncryptedBackupArchive(
        includeHostSecrets: Boolean,
        targets: List<SavedTarget>,
        keyDeck: List<CustomShortcutButton>,
        uiLanguage: String?,
        passphrase: String,
    ): ByteArray = wrapErrors {
        val request = MobileBackupExportRequest(
            includeHostSecrets = includeHostSecrets,
            hosts = targets.map { it.toBackupHostEntry() },
            keyDeck = keyDeck.map { b ->
                MobileShortcutButton(
                    id = b.id,
                    label = b.label,
                    keys = b.keys,
                    description = b.description,
                )
            },
            uiLanguage = uiLanguage,
        )
        uniffiCreateEncryptedBackupArchive(request, passphrase)
    }

    override fun defaultMobileKeyDeck(): List<CustomShortcutButton> =
        uniffiDefaultMobileKeyDeck().map { b ->
            CustomShortcutButton(
                id = b.id,
                label = b.label,
                keys = b.keys,
                description = b.description,
            )
        }

    override fun validateKeyDeckEntry(entry: CustomShortcutButton): CustomShortcutButton =
        wrapErrors {
            val validated = uniffiValidateKeyDeckEntry(
                MobileShortcutButton(
                    id = entry.id,
                    label = entry.label,
                    keys = entry.keys,
                    description = entry.description,
                ),
            )
            CustomShortcutButton(
                id = validated.id,
                label = validated.label,
                keys = validated.keys,
                description = validated.description,
            )
        }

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
        val layout = uniffiComputeViewportLayout(
            viewportW = viewportW,
            viewportH = viewportH,
            desktopW = desktopW.coerceAtLeast(1).toUInt(),
            desktopH = desktopH.coerceAtLeast(1).toUInt(),
            scaleMode = scaleMode.toUniFfi(),
            zoom = zoom,
            panX = panX,
            panY = panY,
            bottomInsetH = bottomInsetH,
        )
        return layout.toDomain()
    }

    override fun applyPinchZoom(
        layout: ViewportLayoutRect,
        targetZoom: Float,
        focusX: Float,
        focusY: Float,
    ): ViewportTransformState {
        val tr = uniffiApplyPinchZoom(layout.toUniFfi(), targetZoom, focusX, focusY)
        return ViewportTransformState(zoom = tr.zoom, panX = tr.panX, panY = tr.panY)
    }

    override fun viewportPointToDesktop(
        viewX: Float,
        viewY: Float,
        layout: ViewportLayoutRect,
    ): DesktopCoordinate {
        val pt = uniffiViewportPointToDesktop(viewX, viewY, layout.toUniFfi())
        return DesktopCoordinate(x = pt.x, y = pt.y, inBounds = pt.inBounds)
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
        val tr = uniffiComputeKeyboardSafePan(
            viewportW = viewportW,
            viewportH = viewportH,
            keyboardInsetH = keyboardInsetH,
            toolbarH = toolbarH,
            cursorDesktopX = cursorDesktopX,
            cursorDesktopY = cursorDesktopY,
            layout = layout.toUniFfi(),
        )
        return ViewportTransformState(zoom = tr.zoom, panX = tr.panX, panY = tr.panY)
    }

    override fun i18nT(localeBcp47: String, key: String): String? =
        try {
            uniffiI18nT(localeBcp47, key)
        } catch (_: MobileException) {
            null
        }

    override fun i18nTFmt(
        localeBcp47: String,
        key: String,
        args: Map<String, String>,
    ): String? =
        try {
            uniffiI18nTFmt(
                localeBcp47,
                key,
                args.entries.map { MobileKeyValueArg(it.key, it.value) },
            )
        } catch (_: MobileException) {
            null
        }

    override fun i18nTPlural(
        localeBcp47: String,
        key: String,
        count: Long,
        args: Map<String, String>,
    ): String? =
        try {
            uniffiI18nTPlural(
                localeBcp47,
                key,
                count.coerceAtLeast(0L).toULong(),
                args.entries.map { MobileKeyValueArg(it.key, it.value) },
            )
        } catch (_: MobileException) {
            null
        }

    override fun i18nSupportedLocales(uiLocaleBcp47: String): List<LocaleChoice> =
        uniffiI18nSupportedLocales(uiLocaleBcp47).map { loc ->
            LocaleChoice(
                bcp47 = loc.bcp47,
                nativeName = loc.nativeName,
                englishName = loc.englishName,
                localizedName = loc.localizedName,
                pickerLabel = loc.pickerLabel,
            )
        }

    override fun i18nResolveOsLocale(osTag: String): String = uniffiI18nResolveOsLocale(osTag)
}

private class UniFfiDesktopSessionHandle(
    private val session: MobileDesktopSession,
) : DesktopSessionHandle {
    override fun disconnect() = session.disconnect()
    override fun setNetworkChanged() = session.setNetworkChanged()
    override fun sendMouse(x: Int, y: Int, buttonMask: Int) =
        session.sendMouse(x, y, buttonMask.toUInt())

    override fun sendWheel(x: Int, y: Int, buttonMask: Int, deltaY: Short, deltaX: Short) =
        session.sendWheel(x, y, buttonMask.toUInt(), deltaY, deltaX)

    override fun sendMonitorMouse(
        monitorIndex: Int,
        x: Int,
        y: Int,
        buttonMask: Int,
        deltaY: Short,
        deltaX: Short,
    ) = session.sendMonitorMouse(
        monitorIndex.coerceAtLeast(0).toUInt(),
        x,
        y,
        buttonMask.toUInt(),
        deltaY,
        deltaX,
    )

    override fun sendRelativeMouse(
        dx: Int,
        dy: Int,
        buttonMask: Int,
        deltaY: Short,
        deltaX: Short,
    ): Boolean = session.sendRelativeMouse(dx, dy, (buttonMask and 0xFF).toUByte(), deltaY, deltaX)

    override fun sendTouchEvent(monitorIndex: Int, contacts: List<RemoteTouchContact>) = wrapErrors {
        session.sendTouchEvent(
            monitorIndex = monitorIndex.coerceAtLeast(0).toUInt(),
            contacts = contacts.map { c ->
                MobileTouchContact(
                    contactId = c.contactId.coerceAtLeast(0).toUInt(),
                    phase = when (c.phase) {
                        TouchContactPhase.DOWN -> MobileTouchPhase.DOWN
                        TouchContactPhase.MOVE -> MobileTouchPhase.MOVE
                        TouchContactPhase.UP -> MobileTouchPhase.UP
                        TouchContactPhase.CANCEL -> MobileTouchPhase.CANCEL
                    },
                    flags = (c.flags and 0xFF).toUByte(),
                    x = c.x,
                    y = c.y,
                    contactWidth = c.contactWidth.coerceIn(0, 65535).toUShort(),
                    contactHeight = c.contactHeight.coerceIn(0, 65535).toUShort(),
                    pressure = c.pressure.coerceIn(0, 1024).toUShort(),
                )
            },
        )
    }

    override fun sendKey(keysym: Int, pressed: Boolean) = session.sendKey(keysym.toUInt(), pressed)

    override fun sendKeyName(keyName: String, pressed: Boolean) = wrapErrors {
        session.sendKeyName(keyName, pressed)
    }

    override fun sendText(text: String) = session.sendText(text)

    override fun sendHotkey(keys: List<String>) = wrapErrors {
        session.sendHotkey(keys)
    }

    override fun sendClipboardText(text: String) = session.sendClipboardText(text)

    override fun selectMonitor(monitorIndex: Int) =
        session.selectMonitor(monitorIndex.coerceAtLeast(0).toUInt())

    override fun requestKeyframe() = session.requestKeyframe()

    override fun requestResize(width: Int, height: Int) =
        session.requestResize(width.coerceAtLeast(320).toUInt(), height.coerceAtLeast(240).toUInt())

    override fun setAudioEnabled(enabled: Boolean) = session.setAudioEnabled(enabled)

    override fun setVideoCodecConfig(config: VideoCodecSettings) = wrapErrors {
        session.setVideoCodecConfig(config.toUniFfi())
    }

    override fun reportVideoDecodeOk() = session.reportVideoDecodeOk()

    override fun reportVideoDecodeError(monitorIndex: Int): VideoCodecPreference = wrapErrors {
        session.reportVideoDecodeError(monitorIndex.coerceAtLeast(0).toUInt()).toDomain()
    }

    override fun close() {
        session.disconnect()
        session.close()
    }
}

private inline fun <T> wrapErrors(block: () -> T): T =
    try {
        block()
    } catch (e: MobileException) {
        throw e.toCoreBridgeException()
    }

private suspend inline fun <T> wrapErrorsSuspend(crossinline block: suspend () -> T): T =
    try {
        block()
    } catch (e: MobileException) {
        throw e.toCoreBridgeException()
    }

private fun MobileException.toCoreBridgeException(): CoreBridgeException = when (this) {
    is MobileException.InvalidArgument -> CoreBridgeException(CoreBridgeException.Kind.INVALID_ARGUMENT, this.detail, cause = this)
    is MobileException.Network -> CoreBridgeException(CoreBridgeException.Kind.NETWORK, this.detail, cause = this)
    is MobileException.TlsCertPinMismatch -> CoreBridgeException(CoreBridgeException.Kind.TLS_CERT_PIN_MISMATCH, this.detail, cause = this)
    is MobileException.AuthFailed -> CoreBridgeException(CoreBridgeException.Kind.AUTH_FAILED, this.detail, cause = this)
    is MobileException.VaultLocked -> CoreBridgeException(CoreBridgeException.Kind.VAULT_LOCKED, this.detail, cause = this)
    is MobileException.RateLimited -> CoreBridgeException(CoreBridgeException.Kind.RATE_LIMITED, this.detail, retryAfterSecs = this.retryAfterSecs.toLong(), cause = this)
    is MobileException.UnsupportedByHost -> CoreBridgeException(CoreBridgeException.Kind.UNSUPPORTED_BY_HOST, this.detail, cause = this)
    is MobileException.PermissionDenied -> CoreBridgeException(CoreBridgeException.Kind.PERMISSION_DENIED, this.detail, cause = this)
    is MobileException.NotFound -> CoreBridgeException(CoreBridgeException.Kind.NOT_FOUND, this.detail, cause = this)
    is MobileException.Conflict -> CoreBridgeException(CoreBridgeException.Kind.CONFLICT, this.detail, cause = this)
    is MobileException.Timeout -> CoreBridgeException(CoreBridgeException.Kind.TIMEOUT, this.detail, cause = this)
    is MobileException.Disconnected -> CoreBridgeException(CoreBridgeException.Kind.DISCONNECTED, this.detail, cause = this)
    is MobileException.Codec -> CoreBridgeException(CoreBridgeException.Kind.CODEC, this.detail, cause = this)
    is MobileException.Backup -> CoreBridgeException(CoreBridgeException.Kind.BACKUP, this.detail, cause = this)
    is MobileException.Internal -> CoreBridgeException(CoreBridgeException.Kind.INTERNAL, this.detail, cause = this)
}

private fun SessionConnectOptions.toUniFfi(): MobileHostConfig = MobileHostConfig(
    protocol = target.protocol.toUniFfi(),
    hostname = target.hostname,
    port = target.port.coerceIn(1, 65535).toUShort(),
    name = target.name,
    username = target.username,
    password = target.password,
    domain = target.domain,
    rdpSecurity = target.rdpSecurity.toUniFfi(),
    ignoreCert = target.ignoreCert,
    pinnedCertSha256 = target.pinnedCertSha256,
    transportMode = target.transportMode.toUniFfi(),
    width = target.width.coerceIn(320, 7680).toUInt(),
    height = target.height.coerceIn(240, 4320).toUInt(),
    dpi = target.dpi.coerceIn(72, 480).toUInt(),
    enableAudio = target.enableAudio,
    sshTunnel = target.sshTunnel?.takeIf { it.enabled }?.toUniFfi(),
    clientName = clientName,
    hardwareVideoH264 = hardwareVideoH264,
    hardwareVideoHevc = hardwareVideoHevc,
    multiMonitorVideo = multiMonitorVideo,
    initialVideoConfig = initialVideoConfig?.toUniFfi(),
    autoReconnect = autoReconnect,
    enableTouchInput = enableTouchInput,
    enableGamepad = enableGamepad,
    enableMobileAbr = enableMobileAbr,
)

private fun SavedSshTunnel.toUniFfi(): MobileSshTunnelConfig = MobileSshTunnelConfig(
    enabled = enabled,
    jumpHost = jumpHost,
    jumpPort = jumpPort.coerceIn(1, 65535).toUShort(),
    username = username,
    authMethod = when (authMethod) {
        SshAuthMode.PRIVATE_KEY -> MobileSshAuthMethod.PRIVATE_KEY
        SshAuthMode.PASSWORD -> MobileSshAuthMethod.PASSWORD
    },
    privateKeyPem = privateKeyPem,
    keyPassphrase = keyPassphrase,
    password = password,
    pinnedHostKeySha256 = pinnedHostKeySha256,
    useKnownHosts = useKnownHosts,
)

private fun MobileSshTunnelConfig.toDomain(): SavedSshTunnel = SavedSshTunnel(
    enabled = enabled,
    jumpHost = jumpHost,
    jumpPort = jumpPort.toInt(),
    username = username,
    authMethod = when (authMethod) {
        MobileSshAuthMethod.PRIVATE_KEY -> SshAuthMode.PRIVATE_KEY
        MobileSshAuthMethod.PASSWORD -> SshAuthMode.PASSWORD
    },
    privateKeyPem = privateKeyPem,
    keyPassphrase = keyPassphrase,
    password = password,
    pinnedHostKeySha256 = pinnedHostKeySha256,
    useKnownHosts = useKnownHosts,
)

private fun SavedTarget.toBackupHostEntry(): MobileBackupHostEntry = MobileBackupHostEntry(
    id = id,
    name = name,
    description = description,
    protocol = protocol.toUniFfi(),
    hostname = hostname,
    port = port.coerceIn(1, 65535).toUShort(),
    username = username,
    password = password,
    domain = domain,
    rdpSecurity = rdpSecurity.toUniFfi(),
    ignoreCert = ignoreCert,
    pinnedCertSha256 = pinnedCertSha256,
    transportMode = transportMode.toUniFfi(),
    macAddress = macAddress,
    wolBroadcast = wolBroadcast,
    width = width.toUInt(),
    height = height.toUInt(),
    dpi = dpi.toUInt(),
    enableAudio = enableAudio,
    sshTunnel = sshTunnel?.toUniFfi(),
    tags = tags,
    createdAt = createdAtIso,
    updatedAt = updatedAtIso,
)

private fun MobileBackupHostEntry.toDomain(): SavedTarget = SavedTarget(
    id = id,
    name = name,
    description = description,
    protocol = protocol.toDomain(),
    hostname = hostname,
    port = port.toInt(),
    username = username,
    password = password,
    domain = domain,
    rdpSecurity = rdpSecurity.toDomain(),
    ignoreCert = ignoreCert,
    pinnedCertSha256 = pinnedCertSha256,
    transportMode = transportMode.toDomain(),
    macAddress = macAddress,
    wolBroadcast = wolBroadcast,
    width = width?.toInt() ?: 1920,
    height = height?.toInt() ?: 1080,
    dpi = dpi?.toInt() ?: 96,
    enableAudio = enableAudio,
    sshTunnel = sshTunnel?.toDomain(),
    tags = tags,
    createdAtIso = createdAt,
    updatedAtIso = updatedAt,
)

private fun TargetProtocol.toUniFfi(): MobileProtocol = when (this) {
    TargetProtocol.NATIVE -> MobileProtocol.NATIVE
    TargetProtocol.RDP -> MobileProtocol.RDP
    TargetProtocol.VNC -> MobileProtocol.VNC
}

private fun MobileProtocol.toDomain(): TargetProtocol = when (this) {
    MobileProtocol.NATIVE -> TargetProtocol.NATIVE
    MobileProtocol.RDP -> TargetProtocol.RDP
    MobileProtocol.VNC -> TargetProtocol.VNC
}

private fun TransportMode.toUniFfi(): MobileTransportMode = when (this) {
    TransportMode.AUTO -> MobileTransportMode.AUTO
    TransportMode.QUIC -> MobileTransportMode.QUIC
    TransportMode.TCP -> MobileTransportMode.TCP
}

private fun MobileTransportMode.toDomain(): TransportMode = when (this) {
    MobileTransportMode.AUTO -> TransportMode.AUTO
    MobileTransportMode.QUIC -> TransportMode.QUIC
    MobileTransportMode.TCP -> TransportMode.TCP
}

private fun RdpSecurityMode.toUniFfi(): MobileRdpSecurity = when (this) {
    RdpSecurityMode.ANY -> MobileRdpSecurity.ANY
    RdpSecurityMode.NLA -> MobileRdpSecurity.NLA
    RdpSecurityMode.TLS -> MobileRdpSecurity.TLS
    RdpSecurityMode.RDP -> MobileRdpSecurity.RDP
}

private fun MobileRdpSecurity.toDomain(): RdpSecurityMode = when (this) {
    MobileRdpSecurity.ANY -> RdpSecurityMode.ANY
    MobileRdpSecurity.NLA -> RdpSecurityMode.NLA
    MobileRdpSecurity.TLS -> RdpSecurityMode.TLS
    MobileRdpSecurity.RDP -> RdpSecurityMode.RDP
}

private fun ActiveVideoCodec.toUniFfi(): MobileActiveVideoCodec = when (this) {
    ActiveVideoCodec.TILES -> MobileActiveVideoCodec.TILES
    ActiveVideoCodec.H264 -> MobileActiveVideoCodec.H264
    ActiveVideoCodec.HEVC -> MobileActiveVideoCodec.HEVC
}

private fun MobileActiveVideoCodec.toDomain(): ActiveVideoCodec = when (this) {
    MobileActiveVideoCodec.TILES -> ActiveVideoCodec.TILES
    MobileActiveVideoCodec.H264 -> ActiveVideoCodec.H264
    MobileActiveVideoCodec.HEVC -> ActiveVideoCodec.HEVC
}

private fun VideoCodecPreference.toUniFfi(): MobileVideoCodecMode = when (this) {
    VideoCodecPreference.AUTO -> MobileVideoCodecMode.AUTO
    VideoCodecPreference.TILES -> MobileVideoCodecMode.TILES
    VideoCodecPreference.H264 -> MobileVideoCodecMode.H264
    VideoCodecPreference.HEVC -> MobileVideoCodecMode.HEVC
}

private fun MobileVideoCodecMode.toDomain(): VideoCodecPreference = when (this) {
    MobileVideoCodecMode.AUTO -> VideoCodecPreference.AUTO
    MobileVideoCodecMode.TILES -> VideoCodecPreference.TILES
    MobileVideoCodecMode.H264 -> VideoCodecPreference.H264
    MobileVideoCodecMode.HEVC -> VideoCodecPreference.HEVC
}

private fun VideoCodecSettings.toUniFfi(): MobileVideoCodecConfig = MobileVideoCodecConfig(
    mode = mode.toUniFfi(),
    maxBitrateKbps = maxBitrateKbps.coerceAtLeast(0).toUInt(),
    losslessTextRefinement = losslessTextRefinement,
    hdrToneMap = when (hdrToneMap) {
        HdrToneMap.ACES -> MobileHdrToneMap.ACES
        HdrToneMap.REINHARD -> MobileHdrToneMap.REINHARD
    },
    minBitrateKbps = minBitrateKbps.coerceAtLeast(0).toUInt(),
    maxFps = maxFps.coerceAtLeast(0).toUInt(),
    keyframeIntervalSecs = keyframeIntervalSecs.coerceAtLeast(0).toUInt(),
    lowBandwidthProfile = lowBandwidthProfile,
)

private fun MobileTokenRole.toDomain(): TokenRoleKind = when (this) {
    MobileTokenRole.OWNER -> TokenRoleKind.OWNER
    MobileTokenRole.SUPPORT_GUEST -> TokenRoleKind.SUPPORT_GUEST
    MobileTokenRole.AI_AGENT -> TokenRoleKind.AI_AGENT
    MobileTokenRole.VIEW_ONLY -> TokenRoleKind.VIEW_ONLY
    MobileTokenRole.CUSTOM -> TokenRoleKind.CUSTOM
}

private fun MobileMonitorInfo.toDomain(): MonitorDescriptor = MonitorDescriptor(
    index = index.toInt(),
    name = name,
    x = x,
    y = y,
    width = width.toInt(),
    height = height.toInt(),
    isPrimary = isPrimary,
    isHdr = isHdr,
)

private fun MobileSessionState.toDomain(): SessionLifecycleState = when (this) {
    is MobileSessionState.Connecting -> SessionLifecycleState.Connecting
    is MobileSessionState.ApprovalPending -> SessionLifecycleState.ApprovalPending(timeoutSecs.toInt())
    is MobileSessionState.Connected -> SessionLifecycleState.Connected
    is MobileSessionState.Reconnecting -> SessionLifecycleState.Reconnecting(
        attempt = attempt.toInt(),
        maxAttempts = maxAttempts.toInt(),
        delayMs = delayMs.toLong(),
        reason = reason,
    )
    is MobileSessionState.Disconnected -> SessionLifecycleState.Disconnected(
        reason = reason,
        recoverable = recoverable,
    )
}

private fun MobileSessionCapabilities.toDomain(): SessionCapabilitiesInfo = SessionCapabilitiesInfo(
    protocol = protocol.toDomain(),
    width = width.toInt(),
    height = height.toInt(),
    hostName = hostName,
    hostVersion = hostVersion,
    monitors = monitors.map { it.toDomain() },
    activeMonitor = activeMonitor.toInt(),
    activeTransport = when (activeTransport) {
        MobileActiveTransport.TCP -> ActiveTransport.TCP
        MobileActiveTransport.QUIC -> ActiveTransport.QUIC
        MobileActiveTransport.SSH_TCP -> ActiveTransport.SSH_TCP
    },
    tokenRole = tokenRole?.toDomain(),
    tokenLabel = tokenLabel,
    tokenExpiresAt = tokenExpiresAt,
    inputAllowed = inputAllowed,
    clipboardAllowed = clipboardAllowed,
    filesAllowed = filesAllowed,
    audioSupported = audioSupported,
    audioAllowed = audioAllowed,
    cursorShapeSupported = cursorShapeSupported,
    multiMonitorSupported = multiMonitorSupported,
    videoH264Supported = videoH264Supported,
    videoHevcSupported = videoHevcSupported,
    videoEncoderName = videoEncoderName,
    relativeMouseSupported = relativeMouseSupported,
    touchInputSupported = touchInputSupported,
    mobileAbrSupported = mobileAbrSupported,
    privacyCurtainSupported = privacyCurtainSupported,
    privacyCurtainActive = privacyCurtainActive,
    remoteShellSupported = remoteShellSupported,
    fileBrowserSupported = fileBrowserSupported,
    gamepadSupported = gamepadSupported,
)

private fun ViewportScaleMode.toUniFfi(): MobileViewportScaleMode = when (this) {
    ViewportScaleMode.FIT -> MobileViewportScaleMode.FIT
    ViewportScaleMode.FILL -> MobileViewportScaleMode.FILL
    ViewportScaleMode.ONE_TO_ONE -> MobileViewportScaleMode.ONE_TO_ONE
}

private fun MobileViewportLayout.toDomain(): ViewportLayoutRect = ViewportLayoutRect(
    viewportW = viewportW,
    viewportH = viewportH,
    desktopW = desktopW.toInt(),
    desktopH = desktopH.toInt(),
    scaleMode = when (scaleMode) {
        MobileViewportScaleMode.FIT -> ViewportScaleMode.FIT
        MobileViewportScaleMode.FILL -> ViewportScaleMode.FILL
        MobileViewportScaleMode.ONE_TO_ONE -> ViewportScaleMode.ONE_TO_ONE
    },
    baseScale = baseScale,
    zoom = zoom,
    effectiveScale = effectiveScale,
    renderedW = renderedW,
    renderedH = renderedH,
    offsetX = offsetX,
    offsetY = offsetY,
    panX = panX,
    panY = panY,
    bottomInsetH = bottomInsetH,
)

private fun ViewportLayoutRect.toUniFfi(): MobileViewportLayout = MobileViewportLayout(
    viewportW = viewportW,
    viewportH = viewportH,
    desktopW = desktopW.coerceAtLeast(1).toUInt(),
    desktopH = desktopH.coerceAtLeast(1).toUInt(),
    scaleMode = scaleMode.toUniFfi(),
    baseScale = baseScale,
    zoom = zoom,
    effectiveScale = effectiveScale,
    renderedW = renderedW,
    renderedH = renderedH,
    offsetX = offsetX,
    offsetY = offsetY,
    panX = panX,
    panY = panY,
    bottomInsetH = bottomInsetH,
)
