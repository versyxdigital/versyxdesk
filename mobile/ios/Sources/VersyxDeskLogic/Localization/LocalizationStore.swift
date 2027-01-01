import Combine
import Foundation

/// Typed registry of shared `common.*` keys reused from `crates/versyxdesk-core/src/i18n/keys.rs`
/// across all 12 production locales.
public enum SharedI18nKey: String, CaseIterable, Sendable {
    case on = "common.on"
    case off = "common.off"
    case cancel = "common.cancel"
    case close = "common.close"
    case done = "common.done"
    case copy = "common.copy"
    case copied = "common.copied"
    case retry = "common.retry"
    case apply = "common.apply"
    case refresh = "common.refresh"
    case password = "common.password"
    case save = "common.save"
    case clear = "common.clear"
    case send = "common.send"
    case delete = "common.delete"
    case rename = "common.rename"
    case create = "common.create"
    case approve = "common.approve"
    case deny = "common.deny"
    case restart = "common.restart"
    case paste = "common.paste"
    case connectingHost = "common.connecting_host"
    case reconnectingHost = "common.reconnecting_host"
    case disconnectedHost = "common.disconnected_host"
    case online = "common.online"
    case sleeping = "common.sleeping"
    case offline = "common.offline"
    case connected = "common.connected"
    case connecting = "common.connecting"
    case reconnecting = "common.reconnecting"
    case disconnected = "common.disconnected"
    case reconnect = "common.reconnect"
    case disconnect = "common.disconnect"
    case untagged = "common.untagged"
    case roleOwner = "common.token_role.owner"
    case roleSupportGuest = "common.token_role.support_guest"
    case roleAiAgent = "common.token_role.ai_agent"
    case roleViewOnly = "common.token_role.view_only"
    case roleCustom = "common.token_role.custom"
}

/// Exhaustive typed registry of all 425 `mobile.*` localization keys defined in
/// `crates/versyxdesk-core/src/i18n/keys.rs` across all 12 production locales.
public enum MobileI18nKey: String, CaseIterable, Sendable {
    // Navigation & Settings (5)
    case navMissionControl = "mobile.nav.mission_control"
    case navCompanion = "mobile.nav.companion"
    case navSettings = "mobile.nav.settings"
    case navLanguage = "mobile.nav.language"
    case navLanguagePickerTitle = "mobile.nav.language_picker_title"

    // Input Modes, Virtual Mouse & Keyboard Bar (16)
    case inputTrackpad = "mobile.input.trackpad"
    case inputDirectTouch = "mobile.input.direct_touch"
    case inputVirtualMouse = "mobile.input.virtual_mouse"
    case inputKeyboard = "mobile.input.keyboard"
    case inputModeInput = "mobile.input.mode_input"
    case inputModeShortcuts = "mobile.input.mode_shortcuts"
    case inputModePcKeys = "mobile.input.mode_pc_keys"
    case inputMouseLmb = "mobile.input.mouse_lmb"
    case inputMouseMmb = "mobile.input.mouse_mmb"
    case inputMouseRmb = "mobile.input.mouse_rmb"
    case inputDragLock = "mobile.input.drag_lock"
    case inputDragLockActive = "mobile.input.drag_lock_active"
    case inputScrollStrip = "mobile.input.scroll_strip"
    case inputViewOnlyBanner = "mobile.input.view_only_banner"
    case inputPointerCaptured = "mobile.input.pointer_captured"
    case inputPointerReleaseHint = "mobile.input.pointer_release_hint"

    // Gaming Keymap Editor & Physical Peripherals (22)
    case keymapTitle = "mobile.keymap.title"
    case keymapEditLayout = "mobile.keymap.edit_layout"
    case keymapDoneEditing = "mobile.keymap.done_editing"
    case keymapProfiles = "mobile.keymap.profiles"
    case keymapNewProfile = "mobile.keymap.new_profile"
    case keymapImportProfile = "mobile.keymap.import_profile"
    case keymapExportProfile = "mobile.keymap.export_profile"
    case keymapAddControl = "mobile.keymap.add_control"
    case keymapDeleteControl = "mobile.keymap.delete_control"
    case keymapControlWasd = "mobile.keymap.control_wasd"
    case keymapControlAnalogStick = "mobile.keymap.control_analog_stick"
    case keymapControlDpad = "mobile.keymap.control_dpad"
    case keymapControlKeyButton = "mobile.keymap.control_key_button"
    case keymapControlRadialMenu = "mobile.keymap.control_radial_menu"
    case keymapControlTouchLook = "mobile.keymap.control_touch_look"
    case keymapPropOpacity = "mobile.keymap.prop_opacity"
    case keymapPropSize = "mobile.keymap.prop_size"
    case keymapPropSensitivity = "mobile.keymap.prop_sensitivity"
    case keymapPropInvertY = "mobile.keymap.prop_invert_y"
    case keymapPropLabel = "mobile.keymap.prop_label"
    case peripheralsControllerConnected = "mobile.peripherals.controller_connected"
    case peripheralsStylusConnected = "mobile.peripherals.stylus_connected"

    // Session Display, Clipboard, Files, Shell & Annotations (13)
    case sessionScaleFit = "mobile.session.scale_fit"
    case sessionScaleFill = "mobile.session.scale_fill"
    case sessionMonitors = "mobile.session.monitors"
    case sessionMatchMobileDisplay = "mobile.session.match_mobile_display"
    case sessionDisplayKeepCountdown = "mobile.session.display_keep_countdown"
    case sessionClipboardSync = "mobile.session.clipboard_sync"
    case sessionClipboardSendPhoto = "mobile.session.clipboard_send_photo"
    case sessionFilesAndBrowser = "mobile.session.files_and_browser"
    case sessionUploadFromDevice = "mobile.session.upload_from_device"
    case sessionShareQueueReady = "mobile.session.share_queue_ready"
    case sessionRemoteShell = "mobile.session.remote_shell"
    case sessionAnnotationsAndChat = "mobile.session.annotations_and_chat"
    case sessionLowBandwidthAbr = "mobile.session.low_bandwidth_abr"

    // QR Pairing & Biometric Vault (8)
    case qrScanQr = "mobile.qr.scan_qr"
    case qrCameraPermissionDenied = "mobile.qr.camera_permission_denied"
    case qrOpenSettings = "mobile.qr.open_settings"
    case qrExpiredLinkWarning = "mobile.qr.expired_link_warning"
    case qrRoleAdvisoryBadge = "mobile.qr.role_advisory_badge"
    case vaultUnlockWithBiometrics = "mobile.vault.unlock_with_biometrics"
    case vaultLockedTitle = "mobile.vault.locked_title"
    case vaultBiometricInvalidatedRecovery = "mobile.vault.biometric_invalidated_recovery"

    // AI Co-Pilot Companion & Notifications (12)
    case companionEmptyTitle = "mobile.companion.empty_title"
    case companionEmptySubtitle = "mobile.companion.empty_subtitle"
    case companionPairDesktop = "mobile.companion.pair_desktop"
    case companionPairedDesktops = "mobile.companion.paired_desktops"
    case companionDesktopVaultLocked = "mobile.companion.desktop_vault_locked"
    case companionPendingApprovals = "mobile.companion.pending_approvals"
    case companionGhostPreviewBadge = "mobile.companion.ghost_preview_badge"
    case companionApprove = "mobile.companion.approve"
    case companionDeny = "mobile.companion.deny"
    case companionStopAllRuns = "mobile.companion.stop_all_runs"
    case companionNotifApprovalTitle = "mobile.companion.notif_approval_title"
    case companionNotifWatcherTitle = "mobile.companion.notif_watcher_title"

    // Complete Mobile UI 12-Locale Coverage (349)
    case commonEdit = "mobile.common.edit"
    case commonRemove = "mobile.common.remove"
    case commonReset = "mobile.common.reset"
    case commonOpen = "mobile.common.open"
    case commonStop = "mobile.common.stop"
    case commonConnect = "mobile.common.connect"
    case commonKeep = "mobile.common.keep"
    case commonRevert = "mobile.common.revert"
    case commonRequired = "mobile.common.required"
    case commonOptional = "mobile.common.optional"
    case commonAutomatic = "mobile.common.automatic"
    case commonShown = "mobile.common.shown"
    case commonCode = "mobile.common.code"
    case commonWake = "mobile.common.wake"
    case commonWakePc = "mobile.common.wake_pc"
    case commonMoreOptions = "mobile.common.more_options"
    case commonTapToEdit = "mobile.common.tap_to_edit"
    case commonTapAgainToSend = "mobile.common.tap_again_to_send"
    case commonDevicePasscode = "mobile.common.device_passcode"
    case commonFollowsSystemLanguage = "mobile.common.follows_system_language"
    case hostsSearchPlaceholder = "mobile.hosts.search_placeholder"
    case hostsRefreshStatus = "mobile.hosts.refresh_status"
    case hostsGroupByTag = "mobile.hosts.group_by_tag"
    case hostsFilterByTag = "mobile.hosts.filter_by_tag"
    case hostsAllComputers = "mobile.hosts.all_computers"
    case hostsTagFilterActive = "mobile.hosts.tag_filter_active"
    case hostsFilteredByTag = "mobile.hosts.filtered_by_tag"
    case hostsSecurityVault = "mobile.hosts.security_vault"
    case hostsBackupRestore = "mobile.hosts.backup_restore"
    case hostsAddWindowsPc = "mobile.hosts.add_windows_pc"
    case hostsAddPc = "mobile.hosts.add_pc"
    case hostsEditPc = "mobile.hosts.edit_pc"
    case hostsSectionComputers = "mobile.hosts.section_computers"
    case hostsRemoveTitle = "mobile.hosts.remove_title"
    case hostsRemoveMessage = "mobile.hosts.remove_message"
    case hostsRemoveFailed = "mobile.hosts.remove_failed"
    case hostsNoMatchingTitle = "mobile.hosts.no_matching_title"
    case hostsNoMatchingSubtitle = "mobile.hosts.no_matching_subtitle"
    case hostsResetFilters = "mobile.hosts.reset_filters"
    case hostsShareQueueHint = "mobile.hosts.share_queue_hint"
    case hostsEmptyTitle = "mobile.hosts.empty_title"
    case hostsEmptySubtitle = "mobile.hosts.empty_subtitle"
    case hostsQrHostInCopilotToast = "mobile.hosts.qr_host_in_copilot_toast"
    case hostsWolMissingMac = "mobile.hosts.wol_missing_mac"
    case hostsWolSent = "mobile.hosts.wol_sent"
    case hostsWolFailed = "mobile.hosts.wol_failed"
    case hostsPairingExpiredToast = "mobile.hosts.pairing_expired_toast"
    case hostsPairingInvalidToast = "mobile.hosts.pairing_invalid_toast"
    case hostsBackupImportedCount = "mobile.hosts.backup_imported_count"
    case editorPairingAdded = "mobile.editor.pairing_added"
    case editorPairingUpdating = "mobile.editor.pairing_updating"
    case editorPairingExpiredTitle = "mobile.editor.pairing_expired_title"
    case editorPairingExpiredSubtitle = "mobile.editor.pairing_expired_subtitle"
    case editorExpiryExpired = "mobile.editor.expiry_expired"
    case editorExpirySecs = "mobile.editor.expiry_secs"
    case editorExpiryMins = "mobile.editor.expiry_mins"
    case editorExpiryHours = "mobile.editor.expiry_hours"
    case editorExpiryHoursMins = "mobile.editor.expiry_hours_mins"
    case editorNearbyHeader = "mobile.editor.nearby_header"
    case editorNearbyScanning = "mobile.editor.nearby_scanning"
    case editorNearbyEmpty = "mobile.editor.nearby_empty"
    case editorNearbyScanAgain = "mobile.editor.nearby_scan_again"
    case editorNearbyFooter = "mobile.editor.nearby_footer"
    case editorBonjourDenied = "mobile.editor.bonjour_denied"
    case editorBonjourFailed = "mobile.editor.bonjour_failed"
    case editorSectionComputer = "mobile.editor.section_computer"
    case editorFieldName = "mobile.editor.field_name"
    case editorPlaceholderWorkstation = "mobile.editor.placeholder_workstation"
    case editorFieldDescription = "mobile.editor.field_description"
    case editorSectionConnection = "mobile.editor.section_connection"
    case editorFieldAddress = "mobile.editor.field_address"
    case editorFieldProtocol = "mobile.editor.field_protocol"
    case editorAdvanced = "mobile.editor.advanced"
    case editorFieldPort = "mobile.editor.field_port"
    case editorFieldConnectionMode = "mobile.editor.field_connection_mode"
    case editorFieldCertificate = "mobile.editor.field_certificate"
    case editorFieldSecurity = "mobile.editor.field_security"
    case editorRdpSecAny = "mobile.editor.rdp_sec_any"
    case editorRdpSecStandard = "mobile.editor.rdp_sec_standard"
    case editorAllowUntrustedCert = "mobile.editor.allow_untrusted_cert"
    case editorSectionCredentials = "mobile.editor.section_credentials"
    case editorFieldUsername = "mobile.editor.field_username"
    case editorFieldDomain = "mobile.editor.field_domain"
    case editorFieldAccessToken = "mobile.editor.field_access_token"
    case editorShowCredential = "mobile.editor.show_credential"
    case editorHideCredential = "mobile.editor.hide_credential"
    case editorSectionOptions = "mobile.editor.section_options"
    case editorStreamAudio = "mobile.editor.stream_audio"
    case editorFieldTags = "mobile.editor.field_tags"
    case editorCellularFooter = "mobile.editor.cellular_footer"
    case editorSectionMore = "mobile.editor.section_more"
    case editorFieldMacAddress = "mobile.editor.field_mac_address"
    case editorFieldBroadcast = "mobile.editor.field_broadcast"
    case editorSshJumpHost = "mobile.editor.ssh_jump_host"
    case editorUseSshJumpHost = "mobile.editor.use_ssh_jump_host"
    case editorFieldJumpHost = "mobile.editor.field_jump_host"
    case editorFieldSshPort = "mobile.editor.field_ssh_port"
    case editorFieldAuth = "mobile.editor.field_auth"
    case editorAuthPrivateKey = "mobile.editor.auth_private_key"
    case editorFieldPrivateKey = "mobile.editor.field_private_key"
    case editorImportFile = "mobile.editor.import_file"
    case editorKeyLoaded = "mobile.editor.key_loaded"
    case editorFieldKeyPassphrase = "mobile.editor.field_key_passphrase"
    case editorFieldSshPassword = "mobile.editor.field_ssh_password"
    case editorFieldServerFingerprint = "mobile.editor.field_server_fingerprint"
    case editorVerifyServerKey = "mobile.editor.verify_server_key"
    case editorTrustSavedSshHosts = "mobile.editor.trust_saved_ssh_hosts"
    case editorErrLoadSecrets = "mobile.editor.err_load_secrets"
    case editorInfoSshVerified = "mobile.editor.info_ssh_verified"
    case editorErrSshVerify = "mobile.editor.err_ssh_verify"
    case editorErrKeyImport = "mobile.editor.err_key_import"
    case editorErrKeyTooLarge = "mobile.editor.err_key_too_large"
    case editorErrKeyInvalid = "mobile.editor.err_key_invalid"
    case editorErrKeyRead = "mobile.editor.err_key_read"
    case editorInfoKeyLoaded = "mobile.editor.info_key_loaded"
    case editorErrAddressRequired = "mobile.editor.err_address_required"
    case editorErrPortRange = "mobile.editor.err_port_range"
    case editorErrSshHostRequired = "mobile.editor.err_ssh_host_required"
    case qrTitle = "mobile.qr.title"
    case qrRequestingCamera = "mobile.qr.requesting_camera"
    case qrCameraAccessTitle = "mobile.qr.camera_access_title"
    case qrCameraAccessBody = "mobile.qr.camera_access_body"
    case qrPasteLink = "mobile.qr.paste_link"
    case qrPasteLinkTitle = "mobile.qr.paste_link_title"
    case qrUseLink = "mobile.qr.use_link"
    case qrPasteLinkMessage = "mobile.qr.paste_link_message"
    case qrViewfinderHint = "mobile.qr.viewfinder_hint"
    case vaultSectionAppLock = "mobile.vault.section_app_lock"
    case vaultRequireBiometry = "mobile.vault.require_biometry"
    case vaultAutoLock = "mobile.vault.auto_lock"
    case vaultTimeoutImmediately = "mobile.vault.timeout_immediately"
    case vaultTimeout1m = "mobile.vault.timeout_1m"
    case vaultTimeout5m = "mobile.vault.timeout_5m"
    case vaultTimeout15m = "mobile.vault.timeout_15m"
    case vaultDisconnectOnLock = "mobile.vault.disconnect_on_lock"
    case vaultAppLockFooter = "mobile.vault.app_lock_footer"
    case vaultLockAppNow = "mobile.vault.lock_app_now"
    case vaultLockAppFooter = "mobile.vault.lock_app_footer"
    case vaultErrSaveAutolock = "mobile.vault.err_save_autolock"
    case vaultErrSaveLockPref = "mobile.vault.err_save_lock_pref"
    case vaultOverlayLocked = "mobile.vault.overlay_locked"
    case vaultOverlayProtected = "mobile.vault.overlay_protected"
    case vaultUnlockWithName = "mobile.vault.unlock_with_name"
    case backupSectionImport = "mobile.backup.section_import"
    case backupSectionExport = "mobile.backup.section_export"
    case backupFieldFile = "mobile.backup.field_file"
    case backupChooseFile = "mobile.backup.choose_file"
    case backupReviewBackup = "mobile.backup.review_backup"
    case backupSavedCredentials = "mobile.backup.saved_credentials"
    case backupSkippedSandbox = "mobile.backup.skipped_sandbox"
    case backupImportMode = "mobile.backup.import_mode"
    case backupModeMerge = "mobile.backup.mode_merge"
    case backupModeReplace = "mobile.backup.mode_replace"
    case backupBtnMerge = "mobile.backup.btn_merge"
    case backupBtnReplace = "mobile.backup.btn_replace"
    case backupImportFooter = "mobile.backup.import_footer"
    case backupIncludeSecrets = "mobile.backup.include_secrets"
    case backupMinChars = "mobile.backup.min_chars"
    case backupConfirmPassword = "mobile.backup.confirm_password"
    case backupReenterPassword = "mobile.backup.reenter_password"
    case backupCreateBackup = "mobile.backup.create_backup"
    case backupExportFooter = "mobile.backup.export_footer"
    case backupSavedOk = "mobile.backup.saved_ok"
    case backupErrSave = "mobile.backup.err_save"
    case backupErrOpen = "mobile.backup.err_open"
    case backupErrRead = "mobile.backup.err_read"
    case backupErrMismatch = "mobile.backup.err_mismatch"
    case backupRestoredCount = "mobile.backup.restored_count"
    case companionHowToPair = "mobile.companion.how_to_pair"
    case companionPairStep1 = "mobile.companion.pair_step_1"
    case companionPairStep2 = "mobile.companion.pair_step_2"
    case companionPairStep3 = "mobile.companion.pair_step_3"
    case companionSectionDesktop = "mobile.companion.section_desktop"
    case companionUnpairName = "mobile.companion.unpair_name"
    case companionConnectingDesktop = "mobile.companion.connecting_desktop"
    case companionVaultLockedHelp = "mobile.companion.vault_locked_help"
    case companionAgent = "mobile.companion.agent"
    case companionGuardrail = "mobile.companion.guardrail"
    case companionSectionLiveSessions = "mobile.companion.section_live_sessions"
    case companionNoLiveSessions = "mobile.companion.no_live_sessions"
    case companionSharedBoard = "mobile.companion.shared_board"
    case companionSharedBoardSub = "mobile.companion.shared_board_sub"
    case companionTakeOver = "mobile.companion.take_over"
    case companionTakeOverSub = "mobile.companion.take_over_sub"
    case companionStepNum = "mobile.companion.step_num"
    case companionSectionThreads = "mobile.companion.section_threads"
    case companionNoThreads = "mobile.companion.no_threads"
    case companionNewThread = "mobile.companion.new_thread"
    case companionSectionRecentRuns = "mobile.companion.section_recent_runs"
    case companionAgentRun = "mobile.companion.agent_run"
    case companionSectionPlaybooks = "mobile.companion.section_playbooks"
    case companionSectionAlerts = "mobile.companion.section_alerts"
    case companionWatcher = "mobile.companion.watcher"
    case companionLoopbackDetected = "mobile.companion.loopback_detected"
    case companionLoopbackHelp = "mobile.companion.loopback_help"
    case companionSectionPairingLink = "mobile.companion.section_pairing_link"
    case companionPairingLinkFooter = "mobile.companion.pairing_link_footer"
    case companionErrInvalidLink = "mobile.companion.err_invalid_link"
    case companionErrNotConnected = "mobile.companion.err_not_connected"
    case companionThreadDefaultTitle = "mobile.companion.thread_default_title"
    case companionThisPc = "mobile.companion.this_pc"
    case companionThreadNoSessionBanner = "mobile.companion.thread_no_session_banner"
    case companionThreadReadyHost = "mobile.companion.thread_ready_host"
    case companionThreadEmptyTitle = "mobile.companion.thread_empty_title"
    case companionThreadEmptySubtitle = "mobile.companion.thread_empty_subtitle"
    case companionReplyingTo = "mobile.companion.replying_to"
    case companionAskPlaceholder = "mobile.companion.ask_placeholder"
    case companionSendMessage = "mobile.companion.send_message"
    case companionRoleYou = "mobile.companion.role_you"
    case companionStatusAwaitingApproval = "mobile.companion.status_awaiting_approval"
    case companionStatusWorkingStep = "mobile.companion.status_working_step"
    case companionStatusStartingAgent = "mobile.companion.status_starting_agent"
    case companionStatusStoppedPeriod = "mobile.companion.status_stopped_period"
    case companionStatusFinishedPeriod = "mobile.companion.status_finished_period"
    case companionStatusCompleted = "mobile.companion.status_completed"
    case companionStatusStopped = "mobile.companion.status_stopped"
    case companionStatusFailed = "mobile.companion.status_failed"
    case companionStepsCount = "mobile.companion.steps_count"
    case companionActionsCount = "mobile.companion.actions_count"
    case companionReply = "mobile.companion.reply"
    case companionBranchThread = "mobile.companion.branch_thread"
    case companionErrNoLiveSession = "mobile.companion.err_no_live_session"
    case companionErrSendFailed = "mobile.companion.err_send_failed"
    case companionBoardTitle = "mobile.companion.board_title"
    case companionBoardActiveControl = "mobile.companion.board_active_control"
    case companionBoardActiveAgent = "mobile.companion.board_active_agent"
    case companionBoardNoActiveAgent = "mobile.companion.board_no_active_agent"
    case companionBoardQueuedAgent = "mobile.companion.board_queued_agent"
    case companionBoardClaimedTargets = "mobile.companion.board_claimed_targets"
    case companionBoardNotesHeader = "mobile.companion.board_notes_header"
    case companionBoardNotesEmpty = "mobile.companion.board_notes_empty"
    case companionBoardSteerPlaceholder = "mobile.companion.board_steer_placeholder"
    case companionBoardSteerBtn = "mobile.companion.board_steer_btn"
    case companionPlaybookAbout = "mobile.companion.playbook_about"
    case companionPlaybookDetails = "mobile.companion.playbook_details"
    case companionPlaybookSecret = "mobile.companion.playbook_secret"
    case companionPlaybookEnterValue = "mobile.companion.playbook_enter_value"
    case companionPlaybookRun = "mobile.companion.playbook_run"
    case companionPlaybookNoSession = "mobile.companion.playbook_no_session"
    case companionPlaybookResult = "mobile.companion.playbook_result"
    case companionPlaybookPausedSubmit = "mobile.companion.playbook_paused_submit"
    case companionPlaybookCompleted = "mobile.companion.playbook_completed"
    case companionPlaybookIssues = "mobile.companion.playbook_issues"
    case companionPlaybookStepsProgress = "mobile.companion.playbook_steps_progress"
    case companionPlaybookRunFailed = "mobile.companion.playbook_run_failed"
    case companionGhostLoading = "mobile.companion.ghost_loading"
    case companionGhostSubmitBadge = "mobile.companion.ghost_submit_badge"
    case companionGhostType = "mobile.companion.ghost_type"
    case companionGhostHotkey = "mobile.companion.ghost_hotkey"
    case companionGhostKey = "mobile.companion.ghost_key"
    case sessionControlsA11y = "mobile.session.controls_a11y"
    case sessionSectionInput = "mobile.session.section_input"
    case sessionSectionDisplay = "mobile.session.section_display"
    case sessionSectionTools = "mobile.session.section_tools"
    case sessionSectionActions = "mobile.session.section_actions"
    case sessionTouchMode = "mobile.session.touch_mode"
    case sessionAudio = "mobile.session.audio"
    case sessionLockMousePointer = "mobile.session.lock_mouse_pointer"
    case sessionZoom = "mobile.session.zoom"
    case sessionResetZoom = "mobile.session.reset_zoom"
    case sessionAnnotations = "mobile.session.annotations"
    case sessionAnnotationLaser = "mobile.session.annotation_laser"
    case sessionAnnotationDraw = "mobile.session.annotation_draw"
    case sessionSupportChat = "mobile.session.support_chat"
    case sessionPrivacyCurtain = "mobile.session.privacy_curtain"
    case sessionPowerOptions = "mobile.session.power_options"
    case sessionRefreshScreen = "mobile.session.refresh_screen"
    case sessionWaitingApproval = "mobile.session.waiting_approval"
    case sessionWaitingApprovalBody = "mobile.session.waiting_approval_body"
    case sessionReconnectingAttempt = "mobile.session.reconnecting_attempt"
    case sessionRetryingIn = "mobile.session.retrying_in"
    case sessionRetryNow = "mobile.session.retry_now"
    case sessionCertChanged = "mobile.session.cert_changed"
    case sessionMetricResolution = "mobile.session.metric_resolution"
    case sessionMetricCpu = "mobile.session.metric_cpu"
    case sessionMetricMemory = "mobile.session.metric_memory"
    case sessionMetricLoss = "mobile.session.metric_loss"
    case sessionVideoCodec = "mobile.session.video_codec"
    case sessionCodecLosslessTiles = "mobile.session.codec_lossless_tiles"
    case sessionTransportTcp = "mobile.session.transport_tcp"
    case sessionTransportQuic = "mobile.session.transport_quic"
    case sessionTransportSsh = "mobile.session.transport_ssh"
    case sessionBadgeCurtainOn = "mobile.session.badge_curtain_on"
    case sessionBadgeEraser = "mobile.session.badge_eraser"
    case sessionBadgePanZoom = "mobile.session.badge_pan_zoom"
    case sessionBadgeTouch = "mobile.session.badge_touch"
    case sessionDisplayNum = "mobile.session.display_num"
    case sessionDisplayPrimary = "mobile.session.display_primary"
    case sessionDisplayResizeHeader = "mobile.session.display_resize_header"
    case sessionDisplayDpiScale = "mobile.session.display_dpi_scale"
    case sessionDisplayAutoRestore = "mobile.session.display_auto_restore"
    case sessionDisplayRestoreOriginal = "mobile.session.display_restore_original"
    case sessionDisplaySupportedModes = "mobile.session.display_supported_modes"
    case sessionDisplayResizeUnavailable = "mobile.session.display_resize_unavailable"
    case sessionFilesSendTo = "mobile.session.files_send_to"
    case sessionFilesUploadMedia = "mobile.session.files_upload_media"
    case sessionFilesOpenBrowser = "mobile.session.files_open_browser"
    case sessionFilesTransfers = "mobile.session.files_transfers"
    case sessionFilesEmpty = "mobile.session.files_empty"
    case sessionFilesCompletedSize = "mobile.session.files_completed_size"
    case sessionFilesVerified = "mobile.session.files_verified"
    case sessionFilesTransferFailed = "mobile.session.files_transfer_failed"
    case sessionBrowserUnavailable = "mobile.session.browser_unavailable"
    case sessionBrowserNewFolder = "mobile.session.browser_new_folder"
    case sessionBrowserFolderName = "mobile.session.browser_folder_name"
    case sessionBrowserRenameTitle = "mobile.session.browser_rename_title"
    case sessionBrowserNewName = "mobile.session.browser_new_name"
    case sessionBrowserDeleteTitle = "mobile.session.browser_delete_title"
    case sessionBrowserDeleteMessage = "mobile.session.browser_delete_message"
    case sessionShellCopyOutput = "mobile.session.shell_copy_output"
    case sessionShellClose = "mobile.session.shell_close"
    case sessionShellStarting = "mobile.session.shell_starting"
    case sessionShellOpening = "mobile.session.shell_opening"
    case sessionShellPlaceholder = "mobile.session.shell_placeholder"
    case sessionShellDismissKeyboard = "mobile.session.shell_dismiss_keyboard"
    case sessionShellCopied = "mobile.session.shell_copied"
    case sessionShellExited = "mobile.session.shell_exited"
    case sessionShellDisabled = "mobile.session.shell_disabled"
    case sessionPowerTitle = "mobile.session.power_title"
    case sessionPowerControlsHost = "mobile.session.power_controls_host"
    case sessionPowerLock = "mobile.session.power_lock"
    case sessionPowerSleep = "mobile.session.power_sleep"
    case sessionPowerLockDesc = "mobile.session.power_lock_desc"
    case sessionPowerSleepDesc = "mobile.session.power_sleep_desc"
    case sessionPowerRestartDesc = "mobile.session.power_restart_desc"
    case sessionPowerConfirmAction = "mobile.session.power_confirm_action"
    case sessionPowerConfirmLock = "mobile.session.power_confirm_lock"
    case sessionPowerConfirmSleep = "mobile.session.power_confirm_sleep"
    case sessionPowerConfirmRestart = "mobile.session.power_confirm_restart"
    case sessionChatEmpty = "mobile.session.chat_empty"
    case sessionChatPlaceholder = "mobile.session.chat_placeholder"
    case sessionClipboardSent = "mobile.session.clipboard_sent"
    case sessionClipboardSynced = "mobile.session.clipboard_synced"
    case sessionClipboardImageLimit = "mobile.session.clipboard_image_limit"
    case sessionClipboardPhotoCopied = "mobile.session.clipboard_photo_copied"
    case keymapUnbindHost = "mobile.keymap.unbind_host"
    case keymapBindHost = "mobile.keymap.bind_host"
    case keymapImportedName = "mobile.keymap.imported_name"
    case keymapMaxControls = "mobile.keymap.max_controls"
    case keymapSectionAppearance = "mobile.keymap.section_appearance"
    case keymapSectionBinding = "mobile.keymap.section_binding"
    case keymapKeysPlaceholder = "mobile.keymap.keys_placeholder"
    case keymapToggleHold = "mobile.keymap.toggle_hold"
    case keymapSectionCameraLook = "mobile.keymap.section_camera_look"
    case keymapDeadzone = "mobile.keymap.deadzone"
    case keymapVirtualMouseTitle = "mobile.keymap.virtual_mouse_title"
    case keymapVirtualDrag = "mobile.keymap.virtual_drag"
    case keymapVirtualLock = "mobile.keymap.virtual_lock"
    case keymapVirtualHold = "mobile.keymap.virtual_hold"
}

/// Reactive SwiftUI localization store backed by `versyxdesk-mobile-core`'s 12-locale catalog
/// (`en`, `fr`, `it`, `de`, `pl`, `es`, `pt-BR`, `ru`, `uk`, `ja`, `zh-CN`, `ko`).
/// Keeps `L10n.shared` synchronized so both SwiftUI views and non-SwiftUI helpers immediately
/// re-render when the user picks a new language, changes iOS system language, or imports a `.vxdbackup`.
@MainActor
public final class LocalizationStore: ObservableObject {
    @Published public private(set) var selectedLanguageBcp47: String?
    @Published public private(set) var resolvedBcp47: String = "en"
    @Published public private(set) var supportedLocales: [LocaleInfoModel] = []
    @Published public private(set) var systemDefaultLabel: String = "System Default (English)"

    private let coreBridge: VersyxCoreBridgeProtocol
    private let detectedOsLocaleProvider: @Sendable () -> String
    private var lastDetectedOsTag: String = ""

    /// SwiftUI `Locale` matching the active in-app or system language so native UIKit/SwiftUI
    /// chrome, formatters, and alerts follow live language switches.
    public var swiftUILocale: Locale {
        Locale(identifier: resolvedBcp47)
    }

    public init(
        coreBridge: VersyxCoreBridgeProtocol,
        initialSavedLanguage: String? = nil,
        detectedOsLocaleProvider: @escaping @Sendable () -> String = {
            Locale.preferredLanguages.first ?? Locale.current.identifier
        }
    ) {
        self.coreBridge = coreBridge
        self.detectedOsLocaleProvider = detectedOsLocaleProvider
        applyLanguageSelection(initialSavedLanguage)
    }

    /// Re-evaluates the OS preferred language when returning from background in System Default mode.
    public func refreshSystemLocaleIfFollowingSystem() {
        guard selectedLanguageBcp47 == nil else { return }
        let osTag = detectedOsLocaleProvider()
        let nextResolved = coreBridge.resolveOsLocale(osTag)
        let normalized = nextResolved.isEmpty ? "en" : nextResolved
        if normalized != resolvedBcp47 || osTag != lastDetectedOsTag {
            applyLanguageSelection(nil)
        }
    }

    public func applyLanguageSelection(_ savedBcp47: String?) {
        let trimmed = savedBcp47?.trimmingCharacters(in: .whitespacesAndNewlines)
        let selected = (trimmed?.isEmpty == false) ? trimmed : nil
        self.selectedLanguageBcp47 = selected

        let osTag = detectedOsLocaleProvider()
        self.lastDetectedOsTag = osTag
        let effective = selected.map { coreBridge.resolveOsLocale($0) } ?? coreBridge.resolveOsLocale(osTag)
        self.resolvedBcp47 = effective.isEmpty ? "en" : effective

        self.supportedLocales = coreBridge.supportedLocales(uiLocaleBcp47: self.resolvedBcp47)
        self.systemDefaultLabel = coreBridge.systemDefaultLabel(
            uiLocaleBcp47: self.resolvedBcp47,
            detectedOsBcp47: osTag
        )

        let bridge = self.coreBridge
        L10n.shared.configure(
            localeBcp47: self.resolvedBcp47,
            lookup: { locale, key in
                bridge.translate(localeBcp47: locale, key: key)
            },
            formatLookup: { locale, key, args in
                bridge.translateFormatted(localeBcp47: locale, key: key, args: args)
            },
            pluralLookup: { locale, key, count, args in
                bridge.translatePlural(localeBcp47: locale, key: key, count: count, args: args)
            }
        )
    }

    public func common(_ key: SharedI18nKey, fallback: String) -> String {
        tr(key.rawValue, fallback: fallback)
    }

    public func commonFmt(_ key: SharedI18nKey, fallback: String, args: [(String, String)]) -> String {
        trFmt(key.rawValue, fallback: fallback, args: args)
    }

    public func tr(_ key: MobileI18nKey, fallback: String) -> String {
        tr(key.rawValue, fallback: fallback)
    }

    public func tr(_ key: String, fallback: String) -> String {
        if let resolved = coreBridge.translate(localeBcp47: resolvedBcp47, key: key), !resolved.isEmpty {
            return resolved
        }
        return fallback
    }

    public func trFmt(_ key: MobileI18nKey, fallback: String, args: [(String, String)]) -> String {
        trFmt(key.rawValue, fallback: fallback, args: args)
    }

    public func trFmt(_ key: String, fallback: String, args: [(String, String)]) -> String {
        if let resolved = coreBridge.translateFormatted(localeBcp47: resolvedBcp47, key: key, args: args), !resolved.isEmpty {
            return resolved
        }
        return L10n.interpolate(template: fallback, args: args)
    }

    public func trPlural(
        _ key: MobileI18nKey,
        count: UInt64,
        fallbackSingular: String,
        fallbackPlural: String,
        extraArgs: [(String, String)] = []
    ) -> String {
        var allArgs = [("count", String(count))]
        allArgs.append(contentsOf: extraArgs)
        if let resolved = coreBridge.translatePlural(
            localeBcp47: resolvedBcp47,
            key: key.rawValue,
            count: count,
            args: allArgs
        ), !resolved.isEmpty {
            return resolved
        }
        let template = count == 1 ? fallbackSingular : fallbackPlural
        return L10n.interpolate(template: template, args: allArgs)
    }
}
