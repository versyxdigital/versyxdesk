package digital.versyx.versyxdesk.ui.session

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.ui.input.FloatingVirtualMouseOverlay
import digital.versyx.versyxdesk.ui.input.MobileKeyboardBar
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxRadius

@Composable
fun SessionScreen(
    viewModel: SessionViewModel,
    onExitSession: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val state by viewModel.uiState.collectAsState()
    val density = LocalDensity.current
    val imeBottomPx = WindowInsets.ime.getBottom(density).toFloat()
    var keyboardBarHeightPx by remember { mutableFloatStateOf(0f) }

    LaunchedEffect(viewModel) {
        viewModel.startSession()
    }

    LaunchedEffect(imeBottomPx, keyboardBarHeightPx, state.keyboardVisible, state.cursorY) {
        if (state.keyboardVisible) {
            viewModel.onKeyboardInsetsChanged(imeBottomPx, keyboardBarHeightPx)
        } else {
            viewModel.onKeyboardInsetsChanged(0f, 0f)
        }
    }

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(VersyxColors.Stage),
    ) {
        // Primary remote desktop canvas (Hardware SurfaceView + Transparent Overlay + Gestures)
        RemoteViewportSurface(
            state = state,
            coreBridge = viewModel.coreBridge,
            inputController = viewModel.inputController,
            onSurfaceAvailable = viewModel::attachVideoSurface,
            onSurfaceDestroyedSync = viewModel::detachVideoSurfaceSync,
            onViewportSizeChanged = viewModel::onViewportSizeChanged,
            onPinchZoomPan = viewModel::onPinchZoomPan,
        )

        // Compact live Telemetry HUD pill (top-start)
        if (state.showTelemetryHud) {
            SessionTelemetryHud(
                state = state,
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .statusBarsPadding()
                    .padding(start = 12.dp, top = 8.dp),
            )
        }

        // Toggleable Repositionable Floating Virtual Mouse Overlay
        if (state.showFloatingMouse) {
            FloatingVirtualMouseOverlay(
                dragLocked = state.floatingMouseDragLocked,
                containerWidthPx = state.viewportWidthPx,
                containerHeightPx = state.viewportHeightPx,
                initialXFraction = state.floatingMouseXFraction,
                initialYFraction = state.floatingMouseYFraction,
                onButtonStateChanged = { bit, pressed ->
                    viewModel.inputController.setMouseButton(bit, pressed)
                },
                onToggleDragLock = { viewModel.inputController.toggleDragLock() },
                onVerticalScroll = { dy -> viewModel.inputController.sendScroll(deltaY = dy) },
                onPositionChanged = viewModel::saveFloatingMousePosition,
            )
        }

        // Compact edge-docked session menu handle / quick panel
        SessionMenuHandle(
            state = state,
            containerWidthPx = state.viewportWidthPx,
            containerHeightPx = state.viewportHeightPx,
            onToggleExpanded = viewModel::toggleMenuExpanded,
            onSelectScaleMode = viewModel::setScaleMode,
            onSelectInputMode = viewModel::setInputMode,
            onToggleFloatingMouse = viewModel::toggleFloatingMouse,
            onToggleKeyboard = viewModel::toggleKeyboardVisible,
            onToggleAudioMute = viewModel::toggleAudioMute,
            onToggleHud = viewModel::toggleTelemetryHud,
            onSelectCodec = viewModel::setVideoCodecPreference,
            onToggleLowBandwidthAbr = viewModel::setLowBandwidthProfile,
            onRequestKeyframe = viewModel::requestKeyframe,
            onDisconnect = onExitSession,
            onPositionChanged = viewModel::saveMenuHandlePosition,
        )

        // Transient error / status toast
        state.errorToast?.let { toast ->
            Surface(
                shape = RoundedCornerShape(VersyxRadius.Control),
                color = VersyxColors.Elevated,
                border = BorderStroke(1.dp, VersyxColors.AccentWarning),
                modifier = Modifier
                    .align(Alignment.TopCenter)
                    .statusBarsPadding()
                    .padding(top = 46.dp, start = 16.dp, end = 16.dp),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = toast,
                        style = MaterialTheme.typography.bodySmall,
                        color = VersyxColors.TextPrimary,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    IconButton(onClick = viewModel::clearErrorToast) {
                        Icon(Icons.Outlined.Close, contentDescription = "Dismiss", tint = VersyxColors.TextMuted)
                    }
                }
            }
        }

        // Unified 3-Mode Mobile Keyboard Bar anchored above WindowInsets.ime
        if (state.keyboardVisible) {
            Column(
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth()
                    .imePadding()
                    .navigationBarsPadding()
                    .onSizeChanged { sz -> keyboardBarHeightPx = sz.height.toFloat() },
            ) {
                MobileKeyboardBar(
                    mode = state.keyboardMode,
                    stickyModifiers = state.stickyModifiers,
                    keyDeck = state.keyDeck,
                    onSelectMode = viewModel::setKeyboardMode,
                    onDismiss = viewModel::toggleKeyboardVisible,
                    onTypeUnicode = viewModel.inputController::typeUnicodeText,
                    onSendBackspace = { count ->
                        repeat(count.coerceAtMost(64)) {
                            viewModel.inputController.tapKeyName("backspace")
                        }
                    },
                    onSendEnter = { viewModel.inputController.tapKeyName("enter") },
                    onSendHotkey = viewModel.inputController::sendHotkey,
                    onModifierTapped = viewModel::onStickyModifierTapped,
                    onPcKeyTapped = viewModel::onPcKeyTapped,
                    onReleaseStickyModifiers = viewModel::releaseStickyModifiers,
                )
            }
        }

        // Occluding lifecycle overlays (Connecting / Knock-to-Connect / Reconnecting / Disconnected)
        SessionStateOverlay(
            hostName = state.target.name,
            lifecycleState = state.lifecycleState,
            onRetryNow = viewModel::retryReconnectNow,
            onDisconnect = onExitSession,
        )
    }
}
