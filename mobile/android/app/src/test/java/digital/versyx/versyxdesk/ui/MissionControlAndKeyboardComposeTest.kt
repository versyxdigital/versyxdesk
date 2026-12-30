package digital.versyx.versyxdesk.ui

import android.app.Application
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import digital.versyx.versyxdesk.FakeMobileCoreBridge
import digital.versyx.versyxdesk.core.HostReachabilityInfo
import digital.versyx.versyxdesk.core.HostReachabilityState
import digital.versyx.versyxdesk.core.SavedTarget
import digital.versyx.versyxdesk.core.SessionLifecycleState
import digital.versyx.versyxdesk.core.TargetProtocol
import digital.versyx.versyxdesk.input.PcModifierKey
import digital.versyx.versyxdesk.input.StickyModifierState
import digital.versyx.versyxdesk.ui.input.FloatingVirtualMouseOverlay
import digital.versyx.versyxdesk.ui.input.MobileKeyboardBar
import digital.versyx.versyxdesk.ui.missioncontrol.MissionControlScreen
import digital.versyx.versyxdesk.ui.missioncontrol.MissionControlUiState
import digital.versyx.versyxdesk.ui.session.KeyboardBarMode
import digital.versyx.versyxdesk.ui.session.SessionMenuHandle
import digital.versyx.versyxdesk.ui.session.SessionStateOverlay
import digital.versyx.versyxdesk.ui.session.SessionUiState
import digital.versyx.versyxdesk.ui.theme.VersyxTheme
import digital.versyx.versyxdesk.vault.VaultLockState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(
    sdk = [34],
    qualifiers = "w411dp-h915dp-xxhdpi",
    application = Application::class,
)
class MissionControlAndKeyboardComposeTest {

    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun missionControlDisplaysTargetsTagsAndSleepingWolButton() {
        val target = SavedTarget(
            id = "demo-1",
            name = "Studio Workstation",
            protocol = TargetProtocol.NATIVE,
            hostname = "192.0.2.10",
            port = 4685,
            macAddress = "AA:BB:CC:DD:EE:FF",
            tags = listOf("studio"),
        )
        var wakeClicked = false
        val state = MissionControlUiState(
            vaultLockState = VaultLockState.Unlocked,
            allTargets = listOf(target),
            filteredTargets = listOf(target),
            distinctTags = listOf("studio" to 1),
            reachabilityByHostId = mapOf(
                "demo-1" to HostReachabilityInfo("demo-1", HostReachabilityState.SLEEPING),
            ),
        )

        composeRule.setContent {
            VersyxTheme {
                MissionControlScreen(
                    state = state,
                    onSearchChanged = {},
                    onSelectTag = {},
                    onToggleGroupByTag = {},
                    onRefreshReachability = {},
                    onAddTarget = {},
                    onScanQr = {},
                    onOpenVault = {},
                    onLockVault = {},
                    onConnectTarget = {},
                    onWakeTarget = { wakeClicked = true },
                    onEditTarget = {},
                    onDeleteTarget = {},
                    onDismissBanner = {},
                )
            }
        }

        composeRule.onNodeWithText("Studio Workstation").assertIsDisplayed()
        composeRule.onNodeWithText("192.0.2.10:4685").assertIsDisplayed()
        composeRule.onNodeWithText("Wake").performClick()
        assertTrue(wakeClicked)
    }

    @Test
    fun threeModeKeyboardBarSwitchesBetweenInputShortcutsAndPcKeyboard() {
        val deck = FakeMobileCoreBridge().defaultMobileKeyDeck()
        var lastHotkey: List<String>? = null
        var lastPcKey: String? = null

        composeRule.setContent {
            VersyxTheme {
                var mode by remember { mutableStateOf(KeyboardBarMode.INPUT) }
                MobileKeyboardBar(
                    mode = mode,
                    stickyModifiers = mapOf(PcModifierKey.CTRL to StickyModifierState.OFF),
                    keyDeck = deck,
                    onSelectMode = { mode = it },
                    onDismiss = {},
                    onTypeUnicode = {},
                    onSendBackspace = {},
                    onSendEnter = {},
                    onSendHotkey = { lastHotkey = it },
                    onModifierTapped = {},
                    onPcKeyTapped = { lastPcKey = it },
                    onReleaseStickyModifiers = {},
                )
            }
        }

        composeRule.onNodeWithTag("kb_ime_input").assertIsDisplayed()
        composeRule.onNodeWithTag("kb_mode_shortcuts").performClick()
        composeRule.onNodeWithTag("kb_shortcuts_panel").assertIsDisplayed()
        composeRule.onNodeWithText("Alt+Tab").performClick()
        assertEquals(listOf("alt", "tab"), lastHotkey)

        composeRule.onNodeWithTag("kb_mode_pc").performClick()
        composeRule.onNodeWithTag("kb_pc_panel").assertIsDisplayed()
        composeRule.onNodeWithText("Esc").performClick()
        assertEquals("escape", lastPcKey)
    }

    @Test
    fun floatingVirtualMouseAndEdgeDockedMenuHandleRenderOnScreen() {
        val target = SavedTarget(id = "demo-2", name = "Studio PC", hostname = "192.0.2.20")
        val sessionState = SessionUiState(target = target, menuExpanded = false)

        composeRule.setContent {
            VersyxTheme {
                FloatingVirtualMouseOverlay(
                    dragLocked = true,
                    containerWidthPx = 1080f,
                    containerHeightPx = 1200f,
                    initialXFraction = 0.06f,
                    initialYFraction = 0.55f,
                    onButtonStateChanged = { _, _ -> },
                    onToggleDragLock = {},
                    onVerticalScroll = {},
                )
                SessionMenuHandle(
                    state = sessionState,
                    containerWidthPx = 1080f,
                    containerHeightPx = 1200f,
                    onToggleExpanded = {},
                    onSelectScaleMode = {},
                    onSelectInputMode = {},
                    onToggleFloatingMouse = {},
                    onToggleKeyboard = {},
                    onToggleAudioMute = {},
                    onToggleHud = {},
                    onSelectCodec = {},
                    onToggleLowBandwidthAbr = {},
                    onRequestKeyframe = {},
                    onDisconnect = {},
                )
            }
        }
        composeRule.onNodeWithTag("floating_mouse_pod").assertIsDisplayed()
        composeRule.onNodeWithText("DRAG").assertIsDisplayed()
        composeRule.onNodeWithTag("v_mouse_scroll_strip").assertIsDisplayed()
        composeRule.onNodeWithTag("session_menu_handle").assertIsDisplayed()
    }

    @Test
    fun knockToConnectOverlayDisplaysCountdownAndCancel() {
        var cancelled = false
        composeRule.setContent {
            VersyxTheme {
                SessionStateOverlay(
                    hostName = "Studio PC",
                    lifecycleState = SessionLifecycleState.ApprovalPending(timeoutSecs = 45),
                    onRetryNow = {},
                    onDisconnect = { cancelled = true },
                )
            }
        }
        composeRule.onNodeWithText("KNOCK TO CONNECT").assertIsDisplayed()
        composeRule.onNodeWithText("Cancel").performClick()
        assertTrue(cancelled)
    }
}
