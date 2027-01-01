package digital.versyx.versyxdesk.ui

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.AnnotatedString
import digital.versyx.versyxdesk.FakeDesktopSessionHandle
import digital.versyx.versyxdesk.FakeMobileCoreBridge
import digital.versyx.versyxdesk.companion.CompanionAgentRunDto
import digital.versyx.versyxdesk.companion.CompanionApprovalDto
import digital.versyx.versyxdesk.companion.CompanionPlaybookDto
import digital.versyx.versyxdesk.companion.CompanionPlaybookParamDto
import digital.versyx.versyxdesk.core.SavedCompanionBridge
import digital.versyx.versyxdesk.input.RemoteInputController
import digital.versyx.versyxdesk.keymap.KeymapRuntimeController
import digital.versyx.versyxdesk.ui.companion.CompanionConnectionState
import digital.versyx.versyxdesk.ui.companion.CompanionHomeScreen
import digital.versyx.versyxdesk.ui.companion.CompanionPlaybooksSheet
import digital.versyx.versyxdesk.ui.companion.CompanionUiState
import digital.versyx.versyxdesk.ui.keymap.KeymapEditorBar
import digital.versyx.versyxdesk.ui.keymap.VirtualKeymapOverlay
import digital.versyx.versyxdesk.ui.theme.VersyxTheme
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w411dp-h915dp-xxhdpi", application = android.app.Application::class)
class CompanionAndKeymapComposeTest {

    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun companionHomeShowsVaultLockedStateFailClosed() {
        val bridge = SavedCompanionBridge(
            id = "b-1",
            name = "StudioPC",
            host = "198.51.100.10",
            port = 4686,
            pinnedCertSha256 = "a".repeat(64),
            deviceToken = "VXDC-DEMO-0000-1111-2222-3333",
        )
        composeRule.setContent {
            VersyxTheme {
                CompanionHomeScreen(
                    state = CompanionUiState(
                        pairedBridges = listOf(bridge),
                        activeBridgeId = bridge.id,
                        connectionState = CompanionConnectionState.DESKTOP_VAULT_LOCKED,
                        vaultLockedReason = "Desktop Security Vault is locked.",
                    ),
                    onScanPairQr = {},
                    onSelectBridge = {},
                    onConnectActiveBridge = {},
                    onRemoveBridge = {},
                    onRefresh = {},
                    onApprove = {},
                    onDeny = {},
                    onTakeOverSession = {},
                    onStopAllRuns = {},
                    onOpenThread = {},
                    onCreateThread = {},
                    onOpenPlaybooks = {},
                    onDismissBanner = {},
                )
            }
        }
        composeRule.onNodeWithTag("companion_vault_locked_card").assertIsDisplayed()
    }

    @Test
    fun companionHomeRendersGhostApprovalCardAndStopAllRuns() {
        val bridge = SavedCompanionBridge(
            id = "b-1",
            name = "StudioPC",
            host = "198.51.100.10",
            port = 4686,
            pinnedCertSha256 = "a".repeat(64),
            deviceToken = "VXDC-DEMO-0000-1111-2222-3333",
        )
        val approval = CompanionApprovalDto(
            kind = "agent_step",
            sessionId = "sess-1",
            hostId = "h-1",
            hostName = "StudioPC",
            itemId = "step-1",
            label = "Click OK",
            actionSummary = "Click (500, 400)",
            desktopWidth = 1920,
            desktopHeight = 1080,
            action = buildJsonObject {
                put("type", "click")
                put("x", 500)
                put("y", 400)
            },
        )
        var approvedId: String? = null
        var stoppedAll = false

        composeRule.setContent {
            VersyxTheme {
                CompanionHomeScreen(
                    state = CompanionUiState(
                        pairedBridges = listOf(bridge),
                        activeBridgeId = bridge.id,
                        connectionState = CompanionConnectionState.CONNECTED,
                        activeRuns = listOf(CompanionAgentRunDto(runId = "r-1", sessionId = "sess-1", goal = "Deploy")),
                        pendingApprovals = listOf(approval),
                    ),
                    onScanPairQr = {},
                    onSelectBridge = {},
                    onConnectActiveBridge = {},
                    onRemoveBridge = {},
                    onRefresh = {},
                    onApprove = { approvedId = it.itemId },
                    onDeny = {},
                    onTakeOverSession = {},
                    onStopAllRuns = { stoppedAll = true },
                    onOpenThread = {},
                    onCreateThread = {},
                    onOpenPlaybooks = {},
                    onDismissBanner = {},
                )
            }
        }

        composeRule.onNodeWithTag("approval_card_step-1").assertIsDisplayed()
        composeRule.onNodeWithTag("approve_btn_step-1").performClick()
        assertEquals("step-1", approvedId)
        composeRule.onNodeWithTag("companion_stop_all_btn").performClick()
        assertTrue(stoppedAll)
    }

    @Test
    fun companionPlaybooksSheetValidatesRequiredSecretParamAndDispatches() {
        var dispatchedParams: Map<String, String>? = null
        val pb = CompanionPlaybookDto(
            id = "pb-deploy",
            name = "Deploy Release",
            description = "Run automated deploy",
            params = listOf(
                CompanionPlaybookParamDto(name = "api_token", label = "API Token", required = true, secret = true),
            ),
        )
        composeRule.setContent {
            VersyxTheme {
                CompanionPlaybooksSheet(
                    playbooks = listOf(pb),
                    onRunPlaybook = { _, params -> dispatchedParams = params },
                    onDismiss = {},
                )
            }
        }
        composeRule.waitForIdle()
        // Use semantics actions inside ModalBottomSheet under Robolectric to avoid Robolectric
        // 4.14.1 + Material3 1.3.x Dialog pointer drop (Google Issue #372512084).
        composeRule.onNodeWithTag("playbook_item_pb-deploy")
            .assertHasClickAction()
            .performSemanticsAction(SemanticsActions.OnClick)
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("playbook_param_api_token")
            .performSemanticsAction(SemanticsActions.SetText) {
                it(AnnotatedString("demo-secret-123"))
            }
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("playbook_run_confirm_btn")
            .assertHasClickAction()
            .performSemanticsAction(SemanticsActions.OnClick)
        composeRule.waitForIdle()
        assertEquals("demo-secret-123", dispatchedParams?.get("api_token"))
    }

    @Test
    fun virtualKeymapOverlayAndEditorBarRenderAllPresetControls() {
        val core = FakeMobileCoreBridge()
        val preset = core.defaultKeymapPresets().first()
        val handle = FakeDesktopSessionHandle()
        val runtime = KeymapRuntimeController(RemoteInputController(sessionProvider = { handle }), {})
        var doneClicked = false

        composeRule.setContent {
            VersyxTheme {
                VirtualKeymapOverlay(
                    profile = preset,
                    editMode = true,
                    selectedControlId = "wasd",
                    inputAllowed = true,
                    runtimeController = runtime,
                    onSelectControl = {},
                    onMoveControl = { _, _, _ -> },
                )
                KeymapEditorBar(
                    activeProfile = preset,
                    allProfiles = core.defaultKeymapPresets(),
                    onSelectProfile = {},
                    onAddControl = {},
                    onImportJson = {},
                    onExportJson = {},
                    onDoneEditing = { doneClicked = true },
                )
            }
        }

        composeRule.onNodeWithTag("virtual_keymap_overlay").assertIsDisplayed()
        composeRule.onNodeWithTag("keymap_ctrl_wasd").assertIsDisplayed()
        composeRule.onNodeWithTag("keymap_editor_bar").assertIsDisplayed()
        composeRule.onNodeWithTag("keymap_done_editing_btn").performClick()
        assertTrue(doneClicked)
    }
}
