package digital.versyx.versyxdesk.ui

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import digital.versyx.versyxdesk.core.DisplayModeEntryInfo
import digital.versyx.versyxdesk.core.DisplayModeResponseInfo
import digital.versyx.versyxdesk.core.FileBrowserEntryInfo
import digital.versyx.versyxdesk.core.FileBrowserResponseInfo
import digital.versyx.versyxdesk.core.FileBrowserRootInfo
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.core.MonitorDescriptor
import digital.versyx.versyxdesk.core.RemotePowerActionKind
import digital.versyx.versyxdesk.core.RemoteShellKind
import digital.versyx.versyxdesk.core.TerminalRowInfo
import digital.versyx.versyxdesk.core.TerminalSnapshotInfo
import digital.versyx.versyxdesk.core.TerminalStyleRunInfo
import digital.versyx.versyxdesk.ui.session.DisplaySheet
import digital.versyx.versyxdesk.ui.session.FileBrowserSheet
import digital.versyx.versyxdesk.ui.session.PowerActionSheet
import digital.versyx.versyxdesk.ui.session.RemoteShellDrawer
import digital.versyx.versyxdesk.ui.settings.LanguagePickerSheet
import digital.versyx.versyxdesk.ui.theme.VersyxTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w411dp-h915dp-xxhdpi", application = android.app.Application::class)
class PowerUserSheetsComposeTest {

    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun powerActionSheetRequiresTwoStepConfirmationForRestart() {
        var executed: RemotePowerActionKind? = null
        composeRule.setContent {
            VersyxTheme {
                PowerActionSheet(
                    hostName = "StudioPC",
                    powerActionsAllowed = true,
                    privacyCurtainSupported = true,
                    privacyCurtainAllowed = true,
                    privacyCurtainActive = false,
                    privacyCurtainLockLocalInput = false,
                    onTogglePrivacyCurtain = { _, _ -> },
                    onExecutePowerAction = { executed = it },
                    onDismiss = {},
                )
            }
        }

        composeRule.waitForIdle()
        // Use SemanticsActions.OnClick inside ModalBottomSheet/AlertDialog under Robolectric to
        // avoid Robolectric 4.14.1 + Material3 1.3.x Dialog pointer drop (Google Issue #372512084).
        composeRule.onNodeWithTag("power_restart_btn")
            .performScrollTo()
            .assertHasClickAction()
            .performSemanticsAction(SemanticsActions.OnClick)
        composeRule.waitForIdle()
        assertEquals(null, executed)
        composeRule.onNodeWithTag("power_confirm_execute_btn")
            .assertHasClickAction()
            .performSemanticsAction(SemanticsActions.OnClick)
        composeRule.waitForIdle()
        assertEquals(RemotePowerActionKind.RESTART, executed)
    }

    @Test
    fun displaySheetRendersMonitorsMatchDisplayAndKeepRevert() {
        var matchedCalled = false
        composeRule.setContent {
            VersyxTheme {
                DisplaySheet(
                    monitors = listOf(MonitorDescriptor(0, "Display 1", 0, 0, 2560, 1440, true, true)),
                    activeMonitorIndex = 0,
                    displayModeResponse = DisplayModeResponseInfo(
                        ok = true,
                        monitorIndex = 0,
                        currentMode = DisplayModeEntryInfo(2560, 1440, 120),
                        currentDpiScalePct = 125,
                        supportedModes = listOf(DisplayModeEntryInfo(1920, 1080, 60)),
                        modified = true,
                        awaitingConfirm = true,
                    ),
                    displayResizeAllowed = true,
                    viewportWidthPx = 2400,
                    viewportHeightPx = 1080,
                    onSelectMonitor = {},
                    onRefreshModes = {},
                    onApplyMode = { _, _, _, _, _ -> matchedCalled = true },
                    onConfirmMode = {},
                    onRestoreMode = {},
                    onDismiss = {},
                )
            }
        }

        composeRule.waitForIdle()
        composeRule.onNodeWithTag("monitor_chip_0").assertIsDisplayed()
        composeRule.onNodeWithText("Keep Mode").assertIsDisplayed()
        composeRule.onNodeWithTag("match_mobile_display_btn")
            .performScrollTo()
            .assertHasClickAction()
            .performSemanticsAction(SemanticsActions.OnClick)
        composeRule.waitForIdle()
        assertEquals(true, matchedCalled)
    }

    @Test
    fun fileBrowserAndShellAndLanguagePickerRenderCleanly() {
        var pickedLocale: String? = null
        composeRule.setContent {
            VersyxTheme {
                LanguagePickerSheet(
                    selectedPreferenceTag = "system",
                    systemDefaultLabel = "System Default (en)",
                    locales = L10n.FALLBACK_LOCALES,
                    onSelectLanguageTag = { pickedLocale = it },
                    onDismiss = {},
                )
            }
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("lang_opt_ja")
            .performScrollTo()
            .assertHasClickAction()
            .performSemanticsAction(SemanticsActions.OnClick)
        composeRule.waitForIdle()
        assertEquals("ja", pickedLocale)
    }

    @Test
    fun remoteShellAndFileBrowserDisplayStructuredState() {
        composeRule.setContent {
            VersyxTheme {
                FileBrowserSheet(
                    browserState = FileBrowserResponseInfo(
                        ok = true,
                        allowed = true,
                        roots = listOf(FileBrowserRootInfo("C:", "C:\\")),
                        currentPath = "C:\\Users\\Demo",
                        parentPath = "C:\\Users",
                        entries = listOf(FileBrowserEntryInfo("readme.md", false, 512L, 0L, false)),
                    ),
                    transfers = emptyList(),
                    fileBrowserAllowed = true,
                    filesAllowed = true,
                    pendingShareCount = 2,
                    onBrowseRoots = {},
                    onOpenDir = {},
                    onCreateDir = { _, _ -> },
                    onRenameEntry = { _, _ -> },
                    onDeleteEntry = {},
                    onDownloadFile = { _, _ -> },
                    onDownloadFolder = { _, _ -> },
                    onRequestUploadFromDevice = {},
                    onUploadPendingSharedFiles = {},
                    onCancelTransfer = {},
                    onDismiss = {},
                )
            }
        }
        composeRule.onNodeWithTag("upload_from_device_btn").assertIsDisplayed()
        composeRule.onNodeWithText("readme.md").assertIsDisplayed()
    }

    @Test
    fun remoteShellRendersAnsiSnapshot() {
        composeRule.setContent {
            VersyxTheme {
                RemoteShellDrawer(
                    shellOpen = true,
                    shellAllowed = true,
                    activeKind = RemoteShellKind.POWER_SHELL,
                    shellLabel = "PowerShell 7",
                    statusMessage = null,
                    snapshot = TerminalSnapshotInfo(
                        cols = 80,
                        rows = 24,
                        title = "pwsh",
                        cursorVisible = true,
                        cursorRow = 0,
                        cursorCol = 10,
                        altScreenActive = false,
                        scrollbackLen = 0,
                        totalLines = 1,
                        visibleRows = listOf(
                            TerminalRowInfo(
                                text = "PS C:\\> ok",
                                runs = listOf(TerminalStyleRunInfo(0, 10, 0x22C55E, null, true, false, false, false)),
                            ),
                        ),
                    ),
                    onOpenShell = {},
                    onCloseShell = {},
                    onSendLine = {},
                    onSendControlKey = { _, _ -> },
                    onCopyPlainText = {},
                    onClearTerminal = {},
                    onDismiss = {},
                )
            }
        }
        composeRule.onNodeWithTag("remote_shell_drawer").assertIsDisplayed()
        composeRule.onNodeWithText("PS C:\\> ok").assertIsDisplayed()
    }
}
