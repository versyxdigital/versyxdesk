package digital.versyx.versyxdesk.core

import digital.versyx.versyxdesk.keymap.KeymapAction
import digital.versyx.versyxdesk.keymap.KeymapButtonShape
import digital.versyx.versyxdesk.keymap.KeymapControl
import digital.versyx.versyxdesk.keymap.KeymapControlKind
import digital.versyx.versyxdesk.keymap.KeymapProfile
import digital.versyx.versyxdesk.keymap.KeymapRadialSlice
import digital.versyx.versyxdesk.keymap.KeymapStickSide
import uniffi.versyxdesk_mobile_core.MobileActiveTransport
import uniffi.versyxdesk_mobile_core.MobileActiveVideoCodec
import uniffi.versyxdesk_mobile_core.MobileAnnotationPoint
import uniffi.versyxdesk_mobile_core.MobileAnnotationStatus
import uniffi.versyxdesk_mobile_core.MobileApprovalKind
import uniffi.versyxdesk_mobile_core.MobileAudioPacket
import uniffi.versyxdesk_mobile_core.MobileAudioStatus
import uniffi.versyxdesk_mobile_core.MobileBackupExportRequest
import uniffi.versyxdesk_mobile_core.MobileBackupHostEntry
import uniffi.versyxdesk_mobile_core.MobileChunkedTransferResult
import uniffi.versyxdesk_mobile_core.MobileCompanionClient
import uniffi.versyxdesk_mobile_core.MobileCompanionConfig
import uniffi.versyxdesk_mobile_core.MobileCompanionObserver
import uniffi.versyxdesk_mobile_core.MobileCursorShape
import uniffi.versyxdesk_mobile_core.MobileDesktopSession
import uniffi.versyxdesk_mobile_core.MobileDiscoverySource
import uniffi.versyxdesk_mobile_core.MobileDisplayModeEntry
import uniffi.versyxdesk_mobile_core.MobileDisplayModeResponse
import uniffi.versyxdesk_mobile_core.MobileException
import uniffi.versyxdesk_mobile_core.MobileFileBrowserResponse
import uniffi.versyxdesk_mobile_core.MobileFileTransferAck
import uniffi.versyxdesk_mobile_core.MobileFileTransferObserver
import uniffi.versyxdesk_mobile_core.MobileGamepadDriverState
import uniffi.versyxdesk_mobile_core.MobileGamepadReport
import uniffi.versyxdesk_mobile_core.MobileGamepadStatus
import uniffi.versyxdesk_mobile_core.MobileGamepadStatusKind
import uniffi.versyxdesk_mobile_core.MobileHdrToneMap
import uniffi.versyxdesk_mobile_core.MobileHostConfig
import uniffi.versyxdesk_mobile_core.MobileHostReachabilityState
import uniffi.versyxdesk_mobile_core.MobileKeyValueArg
import uniffi.versyxdesk_mobile_core.MobileKeymapAction
import uniffi.versyxdesk_mobile_core.MobileKeymapButtonShape
import uniffi.versyxdesk_mobile_core.MobileKeymapControl
import uniffi.versyxdesk_mobile_core.MobileKeymapControlKind
import uniffi.versyxdesk_mobile_core.MobileKeymapProfile
import uniffi.versyxdesk_mobile_core.MobileKeymapRadialSlice
import uniffi.versyxdesk_mobile_core.MobileKeymapStickSide
import uniffi.versyxdesk_mobile_core.MobileMonitorInfo
import uniffi.versyxdesk_mobile_core.MobileOpusDecoder
import uniffi.versyxdesk_mobile_core.MobilePenEvent
import uniffi.versyxdesk_mobile_core.MobilePenPhase
import uniffi.versyxdesk_mobile_core.MobilePowerAction
import uniffi.versyxdesk_mobile_core.MobilePrivacyCurtainStatus
import uniffi.versyxdesk_mobile_core.MobileProtocol
import uniffi.versyxdesk_mobile_core.MobileRdpSecurity
import uniffi.versyxdesk_mobile_core.MobileReachabilityTarget
import uniffi.versyxdesk_mobile_core.MobileRemoteShellKind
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
import uniffi.versyxdesk_mobile_core.MobileTerminalEmulator
import uniffi.versyxdesk_mobile_core.MobileTerminalSnapshot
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
import uniffi.versyxdesk_mobile_core.defaultKeymapPresets as uniffiDefaultKeymapPresets
import uniffi.versyxdesk_mobile_core.defaultMobileKeyDeck as uniffiDefaultMobileKeyDeck
import uniffi.versyxdesk_mobile_core.discoverNearbyHosts as uniffiDiscoverNearbyHosts
import uniffi.versyxdesk_mobile_core.encodeTerminalKeystroke as uniffiEncodeTerminalKeystroke
import uniffi.versyxdesk_mobile_core.exportKeymapProfileJson as uniffiExportKeymapProfileJson
import uniffi.versyxdesk_mobile_core.hashClipboardImageRgbaSha256 as uniffiHashClipboardImageRgbaSha256
import uniffi.versyxdesk_mobile_core.i18nResolveOsLocale as uniffiI18nResolveOsLocale
import uniffi.versyxdesk_mobile_core.i18nSupportedLocales as uniffiI18nSupportedLocales
import uniffi.versyxdesk_mobile_core.i18nSystemDefaultLabel as uniffiI18nSystemDefaultLabel
import uniffi.versyxdesk_mobile_core.i18nT as uniffiI18nT
import uniffi.versyxdesk_mobile_core.i18nTFmt as uniffiI18nTFmt
import uniffi.versyxdesk_mobile_core.i18nTPlural as uniffiI18nTPlural
import uniffi.versyxdesk_mobile_core.importKeymapProfileJson as uniffiImportKeymapProfileJson
import uniffi.versyxdesk_mobile_core.initMobileCore as uniffiInitMobileCore
import uniffi.versyxdesk_mobile_core.mobileCoreVersion as uniffiMobileCoreVersion
import uniffi.versyxdesk_mobile_core.normalizeCertFingerprint as uniffiNormalizeCertFingerprint
import uniffi.versyxdesk_mobile_core.parseAnnexBAccessUnit as uniffiParseAnnexBAccessUnit
import uniffi.versyxdesk_mobile_core.parseVersyxUri as uniffiParseVersyxUri
import uniffi.versyxdesk_mobile_core.probeHostsReachability as uniffiProbeHostsReachability
import uniffi.versyxdesk_mobile_core.probeSshHostKey as uniffiProbeSshHostKey
import uniffi.versyxdesk_mobile_core.sendWakeOnLan as uniffiSendWakeOnLan
import uniffi.versyxdesk_mobile_core.validateKeyDeckEntry as uniffiValidateKeyDeckEntry
import uniffi.versyxdesk_mobile_core.validateKeymapProfile as uniffiValidateKeymapProfile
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
                callbacks.onClipboardImage(pngBytes, width.toInt(), height.toInt())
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

            override fun onGamepadStatus(status: MobileGamepadStatus) {
                callbacks.onGamepadStatus(status.toDomain())
            }

            override fun onPrivacyCurtainStatus(status: MobilePrivacyCurtainStatus) {
                callbacks.onPrivacyCurtainStatus(
                    PrivacyCurtainStatusInfo(
                        allowed = status.allowed,
                        active = status.active,
                        localInputLocked = status.localInputLocked,
                        message = status.message,
                        error = status.error,
                    ),
                )
            }

            override fun onAnnotationStatus(status: MobileAnnotationStatus) {
                callbacks.onAnnotationStatus(
                    AnnotationStatusInfo(
                        allowed = status.allowed,
                        active = status.active,
                        capturedInVideo = status.capturedInVideo,
                        message = status.message,
                        error = status.error,
                    ),
                )
            }

            override fun onSupportChat(message: MobileSupportChatMessage) {
                callbacks.onSupportChat(
                    SupportChatMessageInfo(
                        id = message.id.toLong(),
                        sender = message.sender,
                        senderName = message.senderName,
                        text = message.text,
                        timestampMs = message.timestampMs,
                        clientMsgId = message.clientMsgId,
                    ),
                )
            }

            override fun onShellEvent(event: MobileShellEvent) {
                callbacks.onShellEvent(event.toDomain())
            }

            override fun onFileTransferAck(ack: MobileFileTransferAck) {
                callbacks.onFileTransferAck(
                    FileTransferAckInfo(
                        filename = ack.filename,
                        ok = ack.ok,
                        savedPath = ack.savedPath,
                        error = ack.error,
                    ),
                )
            }

            override fun onDisplayModeUpdate(response: MobileDisplayModeResponse) {
                callbacks.onDisplayModeUpdate(response.toDomain())
            }

            override fun onError(message: String) {
                callbacks.onError(message)
            }
        }

        val session = MobileDesktopSession.connect(options.toUniFfi(), observer)
        UniFfiDesktopSessionHandle(session)
    }

    override suspend fun connectCompanion(config: CompanionConnectConfig): CompanionClientHandle =
        wrapErrorsSuspend {
            val client = MobileCompanionClient.connect(
                MobileCompanionConfig(
                    host = config.host,
                    port = config.port.coerceIn(1, 65535).toUShort(),
                    pinnedCertSha256 = config.pinnedCertSha256,
                    deviceToken = config.deviceToken,
                    deviceName = config.deviceName,
                    sshTunnel = config.sshTunnel?.takeIf { it.enabled }?.toUniFfi(),
                ),
            )
            UniFfiCompanionClientHandle(client)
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

    override fun createTerminalEmulator(cols: Int, rows: Int): TerminalEmulatorHandle {
        val emu = MobileTerminalEmulator(
            cols = cols.coerceIn(20, 400).toUShort(),
            rows = rows.coerceIn(5, 200).toUShort(),
        )
        return object : TerminalEmulatorHandle {
            override fun feedBytes(bytes: ByteArray) = emu.feedBytes(bytes)
            override fun resize(cols: Int, rows: Int) =
                emu.resize(cols.coerceIn(20, 400).toUShort(), rows.coerceIn(5, 200).toUShort())
            override fun clearAll() = emu.clearAll()
            override fun snapshot(scrollOffsetFromBottom: Int): TerminalSnapshotInfo =
                emu.snapshot(scrollOffsetFromBottom.coerceAtLeast(0).toUInt()).toDomain()
            override fun extractPlainText(maxLines: Int): String =
                emu.extractPlainText(maxLines.coerceAtLeast(1).toUInt())
            override fun title(): String? = emu.title()
            override fun cols(): Int = emu.cols().toInt()
            override fun rows(): Int = emu.rows().toInt()
            override fun altScreenActive(): Boolean = emu.altScreenActive()
            override fun cursorVisible(): Boolean = emu.cursorVisible()
            override fun scrollbackLen(): Int = emu.scrollbackLen().toInt()
            override fun totalLines(): Int = emu.totalLines().toInt()
            override fun close() = emu.close()
        }
    }

    override fun encodeTerminalKeystroke(
        key: String,
        keyChar: String?,
        ctrl: Boolean,
        alt: Boolean,
        shift: Boolean,
    ): ByteArray? = uniffiEncodeTerminalKeystroke(key, keyChar, ctrl, alt, shift)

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
            is MobileVersyxUri.CompanionBridge -> ParsedVersyxUri.Companion(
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

    override fun hashClipboardImageRgbaSha256(pngBytes: ByteArray): String = wrapErrors {
        uniffiHashClipboardImageRgbaSha256(pngBytes)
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

    override fun defaultKeymapPresets(): List<KeymapProfile> =
        uniffiDefaultKeymapPresets().map { it.toDomain() }

    override fun validateKeymapProfile(profile: KeymapProfile): KeymapProfile = wrapErrors {
        uniffiValidateKeymapProfile(profile.toUniFfi()).toDomain()
    }

    override fun importKeymapProfileJson(json: String): KeymapProfile = wrapErrors {
        uniffiImportKeymapProfileJson(json).toDomain()
    }

    override fun exportKeymapProfileJson(profile: KeymapProfile): String = wrapErrors {
        uniffiExportKeymapProfileJson(profile.toUniFfi())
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

    override fun i18nSystemDefaultLabel(uiLocaleBcp47: String, detectedOsBcp47: String): String =
        uniffiI18nSystemDefaultLabel(uiLocaleBcp47, detectedOsBcp47)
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

    override fun sendPenEvent(event: RemotePenEvent): Boolean = wrapErrors {
        session.sendPenEvent(
            MobilePenEvent(
                monitorIndex = event.monitorIndex.coerceAtLeast(0).toUInt(),
                x = event.x,
                y = event.y,
                phase = when (event.phase) {
                    RemotePenPhase.HOVER_ENTER -> MobilePenPhase.HOVER_ENTER
                    RemotePenPhase.HOVER_MOVE -> MobilePenPhase.HOVER_MOVE
                    RemotePenPhase.DOWN -> MobilePenPhase.DOWN
                    RemotePenPhase.MOVE -> MobilePenPhase.MOVE
                    RemotePenPhase.UP -> MobilePenPhase.UP
                    RemotePenPhase.HOVER_LEAVE -> MobilePenPhase.HOVER_LEAVE
                    RemotePenPhase.CANCEL -> MobilePenPhase.CANCEL
                },
                penFlags = (event.penFlags and 0xFF).toUByte(),
                pressure = event.pressure.coerceIn(0, 1024).toUShort(),
                tiltX = event.tiltX.coerceIn(-90, 90).toByte(),
                tiltY = event.tiltY.coerceIn(-90, 90).toByte(),
                rotation = event.rotation.coerceIn(0, 359).toUShort(),
            ),
        )
    }

    override fun sendGamepadEvent(report: GamepadReportInfo) = wrapErrors {
        session.sendGamepadEvent(
            MobileGamepadReport(
                slot = report.slot.coerceIn(0, 3).toUByte(),
                connected = report.connected,
                buttons = (report.buttons and RemoteGamepadBits.VALID_MASK).toUShort(),
                leftTrigger = report.leftTrigger.coerceIn(0, 255).toUByte(),
                rightTrigger = report.rightTrigger.coerceIn(0, 255).toUByte(),
                thumbLx = report.thumbLx,
                thumbLy = report.thumbLy,
                thumbRx = report.thumbRx,
                thumbRy = report.thumbRy,
                seq = (report.seq and 0xFFFF).toUShort(),
            ),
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

    override fun sendClipboardImage(pngBytes: ByteArray) = wrapErrors {
        session.sendClipboardImage(pngBytes)
    }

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

    override fun setPrivacyCurtain(enabled: Boolean, lockLocalInput: Boolean) = wrapErrors {
        session.setPrivacyCurtain(enabled, lockLocalInput)
    }

    override fun sendLaserMove(monitorIndex: Int, x: Int, y: Int, colorRgb: Int): Boolean =
        session.sendLaserMove(
            monitorIndex = monitorIndex.coerceAtLeast(0).toUInt(),
            x = x,
            y = y,
            colorRgb = (colorRgb and 0x00FFFFFF).toUInt(),
        )

    override fun sendLaserOff(): Boolean = session.sendLaserOff()

    override fun sendAnnotationStroke(
        strokeId: Long,
        monitorIndex: Int,
        colorRgb: Int,
        thicknessPx: Int,
        points: List<AnnotationPointInfo>,
        finished: Boolean,
    ): Boolean = session.sendAnnotationStroke(
        strokeId = strokeId.coerceAtLeast(0L).toULong(),
        monitorIndex = monitorIndex.coerceAtLeast(0).toUInt(),
        colorRgb = (colorRgb and 0x00FFFFFF).toUInt(),
        thicknessPx = thicknessPx.coerceIn(1, 32).toUByte(),
        points = points.map { MobileAnnotationPoint(it.x, it.y) },
        finished = finished,
    )

    override fun sendAnnotationClear(): Boolean = session.sendAnnotationClear()

    override fun sendSupportChat(text: String, clientMsgId: String?) = wrapErrors {
        session.sendSupportChat(text, clientMsgId)
    }

    override suspend fun requestPowerAction(action: RemotePowerActionKind): RemotePowerActionResult =
        wrapErrorsSuspend {
            val res = session.requestPowerAction(action.toUniFfi())
            RemotePowerActionResult(
                ok = res.ok,
                action = res.action.toDomain(),
                message = res.message,
                error = res.error,
            )
        }

    override suspend fun requestDisplayModes(monitorIndex: Int): DisplayModeResponseInfo =
        wrapErrorsSuspend {
            session.requestDisplayModes(monitorIndex.coerceAtLeast(0).toUInt()).toDomain()
        }

    override suspend fun applyDisplayMode(
        monitorIndex: Int,
        width: Int,
        height: Int,
        refreshHz: Int?,
        dpiScalePct: Int?,
        autoRestoreOnDisconnect: Boolean,
    ): DisplayModeResponseInfo = wrapErrorsSuspend {
        session.applyDisplayMode(
            monitorIndex = monitorIndex.coerceAtLeast(0).toUInt(),
            width = width.coerceIn(800, 7680).toUInt(),
            height = height.coerceIn(600, 4320).toUInt(),
            refreshHz = refreshHz?.coerceIn(24, 360)?.toUInt(),
            dpiScalePct = dpiScalePct?.coerceIn(100, 300)?.toUInt(),
            autoRestoreOnDisconnect = autoRestoreOnDisconnect,
        ).toDomain()
    }

    override suspend fun confirmDisplayMode(monitorIndex: Int): DisplayModeResponseInfo =
        wrapErrorsSuspend {
            session.confirmDisplayMode(monitorIndex.coerceAtLeast(0).toUInt()).toDomain()
        }

    override suspend fun restoreDisplayMode(monitorIndex: Int): DisplayModeResponseInfo =
        wrapErrorsSuspend {
            session.restoreDisplayMode(monitorIndex.coerceAtLeast(0).toUInt()).toDomain()
        }

    override fun shellOpen(
        shellId: Int,
        kind: RemoteShellKind,
        cols: Int,
        rows: Int,
        initialCwd: String?,
    ) = wrapErrors {
        session.shellOpen(
            shellId = shellId.coerceAtLeast(0).toUInt(),
            kind = kind.toUniFfi(),
            cols = cols.coerceIn(20, 400).toUShort(),
            rows = rows.coerceIn(5, 200).toUShort(),
            initialCwd = initialCwd,
        )
    }

    override fun shellSendInput(shellId: Int, data: ByteArray) = wrapErrors {
        session.shellSendInput(shellId.coerceAtLeast(0).toUInt(), data)
    }

    override fun shellResize(shellId: Int, cols: Int, rows: Int) = wrapErrors {
        session.shellResize(
            shellId = shellId.coerceAtLeast(0).toUInt(),
            cols = cols.coerceIn(20, 400).toUShort(),
            rows = rows.coerceIn(5, 200).toUShort(),
        )
    }

    override fun shellClose(shellId: Int) = wrapErrors {
        session.shellClose(shellId.coerceAtLeast(0).toUInt())
    }

    override fun sendFileSmall(filename: String, data: ByteArray) = wrapErrors {
        session.sendFileSmall(filename, data)
    }

    override suspend fun listRemoteFiles(): List<RemoteFileEntryInfo> = wrapErrorsSuspend {
        session.listRemoteFiles().map {
            RemoteFileEntryInfo(
                name = it.name,
                size = it.size.toLong(),
                modifiedMs = it.modifiedMs,
            )
        }
    }

    override suspend fun browseRemoteRoots(): FileBrowserResponseInfo = wrapErrorsSuspend {
        session.browseRemoteRoots().toDomain()
    }

    override suspend fun browseRemoteDir(path: String): FileBrowserResponseInfo = wrapErrorsSuspend {
        session.browseRemoteDir(path).toDomain()
    }

    override suspend fun createRemoteDir(parentPath: String, name: String): FileBrowserResponseInfo =
        wrapErrorsSuspend {
            session.createRemoteDir(parentPath, name).toDomain()
        }

    override suspend fun renameRemoteEntry(path: String, newName: String): FileBrowserResponseInfo =
        wrapErrorsSuspend {
            session.renameRemoteEntry(path, newName).toDomain()
        }

    override suspend fun deleteRemoteEntry(path: String): FileBrowserResponseInfo =
        wrapErrorsSuspend {
            session.deleteRemoteEntry(path).toDomain()
        }

    override suspend fun walkRemoteFolder(
        baseDir: String?,
        folderName: String,
        cursor: Int,
        maxEntries: Int,
    ): FileBrowserResponseInfo = wrapErrorsSuspend {
        session.walkRemoteFolder(
            baseDir = baseDir,
            folderName = folderName,
            cursor = cursor.coerceAtLeast(0).toUInt(),
            maxEntries = maxEntries.coerceIn(1, 2000).toUShort(),
        ).toDomain()
    }

    override fun allocateTransferId(): Long = session.allocateTransferId().toLong()

    override suspend fun uploadFileChunked(
        transferId: Long,
        localPath: String,
        filename: String,
        remoteDir: String?,
        relativePath: String?,
        observer: FileTransferProgressCallbacks?,
    ): ChunkedTransferResultInfo = wrapErrorsSuspend {
        session.uploadFileChunked(
            transferId = transferId.coerceAtLeast(0L).toULong(),
            localPath = localPath,
            filename = filename,
            remoteDir = remoteDir,
            relativePath = relativePath,
            observer = observer?.toUniFfi(),
        ).toDomain()
    }

    override suspend fun downloadFileChunked(
        transferId: Long,
        remoteFilename: String,
        remoteDir: String?,
        localDestPath: String,
        observer: FileTransferProgressCallbacks?,
    ): ChunkedTransferResultInfo = wrapErrorsSuspend {
        session.downloadFileChunked(
            transferId = transferId.coerceAtLeast(0L).toULong(),
            remoteFilename = remoteFilename,
            remoteDir = remoteDir,
            localDestPath = localDestPath,
            observer = observer?.toUniFfi(),
        ).toDomain()
    }

    override fun cancelFileTransfer(transferId: Long) = wrapErrors {
        session.cancelFileTransfer(transferId.coerceAtLeast(0L).toULong())
    }

    override fun close() {
        session.disconnect()
        session.close()
    }
}

private class UniFfiCompanionClientHandle(
    private val client: MobileCompanionClient,
) : CompanionClientHandle {
    override fun meta(): CompanionSessionMetaInfo {
        val m = client.meta()
        return CompanionSessionMetaInfo(
            deviceId = m.deviceId,
            deviceLabel = m.deviceLabel,
            desktopVersion = m.desktopVersion,
            desktopName = m.desktopName,
            expiresInSecs = m.expiresInSecs.toLong(),
            certSha256Hex = m.certSha256Hex,
        )
    }

    override suspend fun startEventsStream(callbacks: CompanionEventCallbacks) = wrapErrorsSuspend {
        client.startEventsStream(
            object : MobileCompanionObserver {
                override fun onEventJson(eventType: String, payloadJson: String) {
                    callbacks.onEventJson(eventType, payloadJson)
                }

                override fun onVaultLocked(reason: String) {
                    callbacks.onVaultLocked(reason)
                }

                override fun onDisconnected(closeCode: UShort?, reason: String) {
                    callbacks.onDisconnected(closeCode?.toInt(), reason)
                }
            },
        )
    }

    override fun stopEventsStream() = client.stopEventsStream()

    override suspend fun summaryJson(): String = wrapErrorsSuspend { client.summaryJson() }

    override suspend fun sessionDetailJson(sessionId: String): String = wrapErrorsSuspend {
        client.sessionDetailJson(sessionId)
    }

    override suspend fun getSnapshot(
        sessionId: String,
        maxWidth: Int?,
        format: String?,
        withGrid: Boolean,
    ): CompanionSnapshotResult = wrapErrorsSuspend {
        val snap = client.getSnapshot(
            sessionId = sessionId,
            maxWidth = maxWidth?.coerceAtLeast(64)?.toUInt(),
            format = format,
            withGrid = withGrid,
        )
        CompanionSnapshotResult(
            bytes = snap.bytes,
            contentType = snap.contentType,
            desktopWidth = snap.desktopWidth.toInt(),
            desktopHeight = snap.desktopHeight.toInt(),
            frameSeq = snap.frameSeq.toLong(),
            inputEpoch = snap.inputEpoch.toLong(),
        )
    }

    override suspend fun getCoopJson(sessionId: String): String = wrapErrorsSuspend {
        client.getCoopJson(sessionId)
    }

    override suspend fun postCoopNoteJson(
        sessionId: String,
        text: String,
        author: String?,
    ): String = wrapErrorsSuspend {
        client.postCoopNoteJson(sessionId, text, author)
    }

    override suspend fun takeOverSessionJson(sessionId: String): String = wrapErrorsSuspend {
        client.takeOverSessionJson(sessionId)
    }

    override suspend fun listThreadsJson(hostId: String?, includeArchived: Boolean): String =
        wrapErrorsSuspend {
            client.listThreadsJson(hostId, includeArchived)
        }

    override suspend fun createThreadJson(hostId: String, title: String?): String =
        wrapErrorsSuspend {
            client.createThreadJson(hostId, title)
        }

    override suspend fun getThreadJson(threadId: String): String = wrapErrorsSuspend {
        client.getThreadJson(threadId)
    }

    override suspend fun patchThreadJson(
        threadId: String,
        title: String?,
        archived: Boolean?,
    ): String = wrapErrorsSuspend {
        client.patchThreadJson(threadId, title, archived)
    }

    override suspend fun deleteThread(threadId: String) = wrapErrorsSuspend {
        client.deleteThread(threadId)
    }

    override suspend fun branchThreadJson(
        threadId: String,
        messageId: String,
        title: String?,
    ): String = wrapErrorsSuspend {
        client.branchThreadJson(threadId, messageId, title)
    }

    override suspend fun sendThreadMessageJson(threadId: String, requestJson: String): String =
        wrapErrorsSuspend {
            client.sendThreadMessageJson(threadId, requestJson)
        }

    override suspend fun listPlaybooksJson(hostId: String?): String = wrapErrorsSuspend {
        client.listPlaybooksJson(hostId)
    }

    override suspend fun runPlaybookJson(playbookId: String, requestJson: String): String =
        wrapErrorsSuspend {
            client.runPlaybookJson(playbookId, requestJson)
        }

    override suspend fun listRunsJson(sessionId: String?, includeHistory: Boolean): String =
        wrapErrorsSuspend {
            client.listRunsJson(sessionId, includeHistory)
        }

    override suspend fun getRunJson(runId: String, includeScreenshots: Boolean): String =
        wrapErrorsSuspend {
            client.getRunJson(runId, includeScreenshots)
        }

    override suspend fun stopRunsJson(sessionId: String?, runId: String?, all: Boolean): String =
        wrapErrorsSuspend {
            client.stopRunsJson(sessionId, runId, all)
        }

    override suspend fun listApprovalsJson(): String = wrapErrorsSuspend {
        client.listApprovalsJson()
    }

    override suspend fun resolveApproval(
        kind: CompanionApprovalKind,
        sessionId: String?,
        itemId: String,
        approved: Boolean,
    ) = wrapErrorsSuspend {
        client.resolveApproval(
            kind = when (kind) {
                CompanionApprovalKind.AGENT_STEP -> MobileApprovalKind.AGENT_STEP
                CompanionApprovalKind.MCP_CALL -> MobileApprovalKind.MCP_CALL
            },
            sessionId = sessionId,
            itemId = itemId,
            approved = approved,
        )
    }

    override suspend fun logout() = wrapErrorsSuspend {
        client.logout()
    }

    override fun close() {
        runCatching { client.stopEventsStream() }
        client.close()
    }
}

private fun FileTransferProgressCallbacks.toUniFfi(): MobileFileTransferObserver =
    object : MobileFileTransferObserver {
        override fun onProgress(transferId: ULong, bytesTransferred: ULong, totalBytes: ULong) {
            this@toUniFfi.onProgress(transferId.toLong(), bytesTransferred.toLong(), totalBytes.toLong())
        }

        override fun onCompleted(transferId: ULong, savedPath: String?, sha256Hex: String?) {
            this@toUniFfi.onCompleted(transferId.toLong(), savedPath, sha256Hex)
        }

        override fun onFailed(transferId: ULong, cancelled: Boolean, detail: String) {
            this@toUniFfi.onFailed(transferId.toLong(), cancelled, detail)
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
    clipboardImageSupported = clipboardImageSupported,
    cursorShapeSupported = cursorShapeSupported,
    multiMonitorSupported = multiMonitorSupported,
    fileTransferV2Supported = fileTransferV2Supported,
    maxChunkedFileBytes = maxChunkedFileBytes.toLong(),
    powerActionsSupported = powerActionsSupported,
    powerActionsAllowed = powerActionsAllowed,
    hostMacAddress = hostMacAddress,
    displayResizeSupported = displayResizeSupported,
    displayResizeAllowed = displayResizeAllowed,
    videoH264Supported = videoH264Supported,
    videoHevcSupported = videoHevcSupported,
    videoEncoderName = videoEncoderName,
    relativeMouseSupported = relativeMouseSupported,
    penInputSupported = penInputSupported,
    precisionGestureSupported = precisionGestureSupported,
    annotationsSupported = annotationsSupported,
    annotationsAllowed = annotationsAllowed,
    supportChatSupported = supportChatSupported,
    supportChatAllowed = supportChatAllowed,
    touchInputSupported = touchInputSupported,
    mobileAbrSupported = mobileAbrSupported,
    privacyCurtainSupported = privacyCurtainSupported,
    privacyCurtainAllowed = privacyCurtainAllowed,
    privacyCurtainActive = privacyCurtainActive,
    privacyCurtainLocalInputLocked = privacyCurtainLocalInputLocked,
    remoteShellSupported = remoteShellSupported,
    remoteShellAllowed = remoteShellAllowed,
    fileBrowserSupported = fileBrowserSupported,
    fileBrowserAllowed = fileBrowserAllowed,
    gamepadSupported = gamepadSupported,
    gamepadAllowed = gamepadAllowed,
    gamepadDriverAvailable = gamepadDriverAvailable,
)

private fun MobileGamepadStatus.toDomain(): GamepadStatusInfo = GamepadStatusInfo(
    kind = when (kind) {
        MobileGamepadStatusKind.POLICY -> GamepadStatusKind.POLICY
        MobileGamepadStatusKind.SLOT_STATE -> GamepadStatusKind.SLOT_STATE
        MobileGamepadStatusKind.RUMBLE -> GamepadStatusKind.RUMBLE
        MobileGamepadStatusKind.ERROR -> GamepadStatusKind.ERROR
    },
    allowed = allowed,
    driverState = when (driverState) {
        MobileGamepadDriverState.NOT_INSTALLED -> GamepadDriverState.NOT_INSTALLED
        MobileGamepadDriverState.READY -> GamepadDriverState.READY
        MobileGamepadDriverState.ERROR -> GamepadDriverState.ERROR
    },
    slot = slot?.toInt(),
    connected = connected,
    activeSlotsMask = activeSlotsMask.toInt(),
    ledNumber = ledNumber?.toInt(),
    largeMotor = largeMotor.toInt(),
    smallMotor = smallMotor.toInt(),
    errorCode = errorCode,
    message = message,
)

private fun RemotePowerActionKind.toUniFfi(): MobilePowerAction = when (this) {
    RemotePowerActionKind.LOCK -> MobilePowerAction.LOCK
    RemotePowerActionKind.SLEEP -> MobilePowerAction.SLEEP
    RemotePowerActionKind.RESTART -> MobilePowerAction.RESTART
}

private fun MobilePowerAction.toDomain(): RemotePowerActionKind = when (this) {
    MobilePowerAction.LOCK -> RemotePowerActionKind.LOCK
    MobilePowerAction.SLEEP -> RemotePowerActionKind.SLEEP
    MobilePowerAction.RESTART -> RemotePowerActionKind.RESTART
}

private fun MobileDisplayModeEntry.toDomain(): DisplayModeEntryInfo = DisplayModeEntryInfo(
    width = width.toInt(),
    height = height.toInt(),
    refreshHz = refreshHz.toInt(),
)

private fun MobileDisplayModeResponse.toDomain(): DisplayModeResponseInfo = DisplayModeResponseInfo(
    ok = ok,
    monitorIndex = monitorIndex.toInt(),
    currentMode = currentMode?.toDomain(),
    currentDpiScalePct = currentDpiScalePct?.toInt(),
    supportedModes = supportedModes.map { it.toDomain() },
    modified = modified,
    awaitingConfirm = awaitingConfirm,
    error = error,
)

private fun RemoteShellKind.toUniFfi(): MobileRemoteShellKind = when (this) {
    RemoteShellKind.POWER_SHELL -> MobileRemoteShellKind.POWER_SHELL
    RemoteShellKind.WINDOWS_POWER_SHELL -> MobileRemoteShellKind.WINDOWS_POWER_SHELL
    RemoteShellKind.CMD -> MobileRemoteShellKind.CMD
}

private fun MobileRemoteShellKind.toDomain(): RemoteShellKind = when (this) {
    MobileRemoteShellKind.POWER_SHELL -> RemoteShellKind.POWER_SHELL
    MobileRemoteShellKind.WINDOWS_POWER_SHELL -> RemoteShellKind.WINDOWS_POWER_SHELL
    MobileRemoteShellKind.CMD -> RemoteShellKind.CMD
}

private fun MobileShellEvent.toDomain(): RemoteShellEvent = when (this) {
    is MobileShellEvent.Opened -> RemoteShellEvent.Opened(
        shellId = shellId.toInt(),
        shellKind = shellKind.toDomain(),
        shellLabel = shellLabel,
        cwd = cwd,
    )
    is MobileShellEvent.Output -> RemoteShellEvent.Output(
        shellId = shellId.toInt(),
        data = data,
    )
    is MobileShellEvent.Exited -> RemoteShellEvent.Exited(
        shellId = shellId.toInt(),
        exitCode = exitCode,
        reason = reason,
    )
    is MobileShellEvent.PolicyChanged -> RemoteShellEvent.PolicyChanged(
        allowed = allowed,
        message = message,
    )
    is MobileShellEvent.Error -> RemoteShellEvent.Error(
        shellId = shellId.toInt(),
        message = message,
    )
    is MobileShellEvent.SessionDisconnected -> RemoteShellEvent.SessionDisconnected(reason = reason)
}

private fun MobileTerminalSnapshot.toDomain(): TerminalSnapshotInfo = TerminalSnapshotInfo(
    cols = cols.toInt(),
    rows = rows.toInt(),
    title = title,
    cursorVisible = cursorVisible,
    cursorRow = cursorRow?.toInt(),
    cursorCol = cursorCol?.toInt(),
    altScreenActive = altScreenActive,
    scrollbackLen = scrollbackLen.toInt(),
    totalLines = totalLines.toInt(),
    visibleRows = visibleRows.map { row ->
        TerminalRowInfo(
            text = row.text,
            runs = row.runs.map { run ->
                TerminalStyleRunInfo(
                    startByte = run.startByte.toInt(),
                    endByte = run.endByte.toInt(),
                    fgRgb = run.fgRgb.toInt(),
                    bgRgb = run.bgRgb?.toInt(),
                    bold = run.bold,
                    dim = run.dim,
                    italic = run.italic,
                    underline = run.underline,
                )
            },
        )
    },
)

private fun MobileFileBrowserResponse.toDomain(): FileBrowserResponseInfo = FileBrowserResponseInfo(
    ok = ok,
    allowed = allowed,
    roots = roots.map { FileBrowserRootInfo(label = it.label, path = it.path) },
    currentPath = currentPath,
    parentPath = parentPath,
    entries = entries.map {
        FileBrowserEntryInfo(
            name = it.name,
            isDir = it.isDir,
            size = it.size.toLong(),
            modifiedMs = it.modifiedMs,
            readonly = it.readonly,
        )
    },
    walkFiles = walkFiles.map {
        WalkFileEntryInfo(
            relativePath = it.relativePath,
            size = it.size.toLong(),
            modifiedMs = it.modifiedMs,
        )
    },
    walkEmptyDirs = walkEmptyDirs,
    nextCursor = nextCursor?.toInt(),
    truncated = truncated,
    message = message,
    error = error,
)

private fun MobileChunkedTransferResult.toDomain(): ChunkedTransferResultInfo = ChunkedTransferResultInfo(
    transferId = transferId.toLong(),
    bytesTransferred = bytesTransferred.toLong(),
    totalBytes = totalBytes.toLong(),
    savedPath = savedPath,
    sha256Hex = sha256Hex,
    resumedFromBytes = resumedFromBytes.toLong(),
)

private fun MobileKeymapProfile.toDomain(): KeymapProfile = KeymapProfile(
    schemaVersion = schemaVersion.toInt(),
    id = id,
    name = name,
    description = description,
    hostId = hostId,
    controls = controls.map { it.toDomain() },
    updatedAt = updatedAt,
)

private fun KeymapProfile.toUniFfi(): MobileKeymapProfile = MobileKeymapProfile(
    schemaVersion = schemaVersion.coerceAtLeast(1).toUInt(),
    id = id,
    name = name,
    description = description,
    hostId = hostId,
    controls = controls.map { it.toUniFfi() },
    updatedAt = updatedAt,
)

private fun MobileKeymapControl.toDomain(): KeymapControl = KeymapControl(
    id = id,
    x = x,
    y = y,
    size = size,
    opacity = opacity,
    kind = kind.toDomain(),
)

private fun KeymapControl.toUniFfi(): MobileKeymapControl = MobileKeymapControl(
    id = id,
    x = x,
    y = y,
    size = size,
    opacity = opacity,
    kind = kind.toUniFfi(),
)

private fun MobileKeymapControlKind.toDomain(): KeymapControlKind = when (this) {
    is MobileKeymapControlKind.WasdStick -> KeymapControlKind.WasdPad(
        upKey = upKey,
        downKey = downKey,
        leftKey = leftKey,
        rightKey = rightKey,
        sprintKey = sprintKey,
        deadzone = deadzone,
    )
    is MobileKeymapControlKind.AnalogStick -> KeymapControlKind.AnalogStick(
        side = when (side) {
            MobileKeymapStickSide.LEFT -> KeymapStickSide.LEFT
            MobileKeymapStickSide.RIGHT -> KeymapStickSide.RIGHT
        },
        deadzone = deadzone,
        clickButton = clickButton,
    )
    is MobileKeymapControlKind.DPad -> KeymapControlKind.DPad(
        up = up.toDomain(),
        down = down.toDomain(),
        left = left.toDomain(),
        right = right.toDomain(),
    )
    is MobileKeymapControlKind.KeyButton -> KeymapControlKind.KeyButton(
        label = label,
        shape = when (shape) {
            MobileKeymapButtonShape.CIRCLE -> KeymapButtonShape.CIRCLE
            MobileKeymapButtonShape.PILL -> KeymapButtonShape.PILL
        },
        action = action.toDomain(),
        toggleHold = toggleHold,
    )
    is MobileKeymapControlKind.RadialMenu -> KeymapControlKind.RadialMenu(
        label = label,
        slices = slices.map { KeymapRadialSlice(it.label, it.action.toDomain()) },
    )
    is MobileKeymapControlKind.TouchLookPad -> KeymapControlKind.TouchLookPad(
        width = width,
        height = height,
        sensitivity = sensitivity,
        invertY = invertY,
    )
}

private fun KeymapControlKind.toUniFfi(): MobileKeymapControlKind = when (this) {
    is KeymapControlKind.WasdPad -> MobileKeymapControlKind.WasdStick(
        upKey = upKey,
        downKey = downKey,
        leftKey = leftKey,
        rightKey = rightKey,
        sprintKey = sprintKey,
        deadzone = deadzone,
    )
    is KeymapControlKind.AnalogStick -> MobileKeymapControlKind.AnalogStick(
        side = when (side) {
            KeymapStickSide.LEFT -> MobileKeymapStickSide.LEFT
            KeymapStickSide.RIGHT -> MobileKeymapStickSide.RIGHT
        },
        deadzone = deadzone,
        clickButton = clickButton,
    )
    is KeymapControlKind.DPad -> MobileKeymapControlKind.DPad(
        up = up.toUniFfi(),
        down = down.toUniFfi(),
        left = left.toUniFfi(),
        right = right.toUniFfi(),
    )
    is KeymapControlKind.KeyButton -> MobileKeymapControlKind.KeyButton(
        label = label,
        shape = when (shape) {
            KeymapButtonShape.CIRCLE -> MobileKeymapButtonShape.CIRCLE
            KeymapButtonShape.PILL -> MobileKeymapButtonShape.PILL
        },
        action = action.toUniFfi(),
        toggleHold = toggleHold,
    )
    is KeymapControlKind.RadialMenu -> MobileKeymapControlKind.RadialMenu(
        label = label,
        slices = slices.map { MobileKeymapRadialSlice(it.label, it.action.toUniFfi()) },
    )
    is KeymapControlKind.TouchLookPad -> MobileKeymapControlKind.TouchLookPad(
        width = width,
        height = height,
        sensitivity = sensitivity,
        invertY = invertY,
    )
}

private fun MobileKeymapAction.toDomain(): KeymapAction = when (this) {
    is MobileKeymapAction.KeyChord -> KeymapAction.KeyChord(keys)
    is MobileKeymapAction.MouseButton -> KeymapAction.MouseButton(buttonMask.toInt())
    is MobileKeymapAction.MouseWheel -> KeymapAction.MouseWheel(deltaY, deltaX)
    is MobileKeymapAction.GamepadButton -> KeymapAction.GamepadButton(buttonMask.toInt())
    is MobileKeymapAction.GamepadTrigger -> KeymapAction.GamepadTrigger(isRight)
}

private fun KeymapAction.toUniFfi(): MobileKeymapAction = when (this) {
    is KeymapAction.KeyChord -> MobileKeymapAction.KeyChord(keys)
    is KeymapAction.MouseButton -> MobileKeymapAction.MouseButton((buttonMask and 0xFF).toUByte())
    is KeymapAction.MouseWheel -> MobileKeymapAction.MouseWheel(deltaY, deltaX)
    is KeymapAction.GamepadButton -> MobileKeymapAction.GamepadButton((buttonMask and RemoteGamepadBits.VALID_MASK).toUShort())
    is KeymapAction.GamepadTrigger -> MobileKeymapAction.GamepadTrigger(isRight)
}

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
