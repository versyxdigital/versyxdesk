package digital.versyx.versyxdesk.ui.input

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.KeyboardHide
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.core.CustomShortcutButton
import digital.versyx.versyxdesk.input.ImeActionEvent
import digital.versyx.versyxdesk.input.ImeTextDiffEngine
import digital.versyx.versyxdesk.input.PcKeyCap
import digital.versyx.versyxdesk.input.PcKeyboardRows
import digital.versyx.versyxdesk.input.PcModifierKey
import digital.versyx.versyxdesk.input.StickyModifierState
import digital.versyx.versyxdesk.ui.session.KeyboardBarMode
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius

/**
 * Unified 3-Mode Mobile Keyboard Bar anchored directly above `WindowInsets.ime`:
 * - **Input:** Composition-safe Android native soft keyboard (`BasicTextField` + [ImeTextDiffEngine])
 *   routing committed European/Slavic/CJK Unicode text via `typeUnicodeText` plus Backspace/Enter.
 * - **Shortcuts:** One-tap PC shortcut chords + synced Custom Key Deck buttons (`sendHotkey`).
 * - **PC Keyboard:** Tactile PC layout (`Esc`, `F1-F12`, nav keys, QWERTY, inverted-T arrows) with
 *   3-state sticky `Ctrl`/`Alt`/`Shift`/`Win` (`OFF` / `ARMED` / `LOCKED`).
 */
@Composable
fun MobileKeyboardBar(
    mode: KeyboardBarMode,
    stickyModifiers: Map<PcModifierKey, StickyModifierState>,
    keyDeck: List<CustomShortcutButton>,
    onSelectMode: (KeyboardBarMode) -> Unit,
    onDismiss: () -> Unit,
    onTypeUnicode: (String) -> Unit,
    onSendBackspace: (Int) -> Unit,
    onSendEnter: () -> Unit,
    onSendHotkey: (List<String>) -> Unit,
    onModifierTapped: (PcModifierKey) -> Unit,
    onPcKeyTapped: (String) -> Unit,
    onReleaseStickyModifiers: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val imeEngine = remember { ImeTextDiffEngine() }
    var textFieldValue by remember { mutableStateOf(imeEngine.initialValue()) }
    var composingPreview by remember { mutableStateOf("") }
    val focusRequester = remember { FocusRequester() }
    val softwareKeyboard = LocalSoftwareKeyboardController.current

    LaunchedEffect(mode) {
        if (mode == KeyboardBarMode.INPUT) {
            textFieldValue = imeEngine.reset()
            composingPreview = ""
            runCatching { focusRequester.requestFocus() }
            softwareKeyboard?.show()
        } else {
            softwareKeyboard?.hide()
        }
    }

    DisposableEffect(Unit) {
        onDispose {
            softwareKeyboard?.hide()
            onReleaseStickyModifiers()
        }
    }

    Surface(
        color = VersyxColors.Surface,
        border = BorderStroke(1.dp, VersyxColors.Hairline),
        modifier = modifier
            .fillMaxWidth()
            .testTag("mobile_keyboard_bar"),
    ) {
        Column(modifier = Modifier.fillMaxWidth()) {
            // Compact 36dp mode switcher + sticky modifier pills
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(VersyxColors.Input)
                    .padding(horizontal = 8.dp, vertical = 5.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                ModePill(
                    label = "Input",
                    selected = mode == KeyboardBarMode.INPUT,
                    testTag = "kb_mode_input",
                    onClick = { onSelectMode(KeyboardBarMode.INPUT) },
                )
                ModePill(
                    label = "Shortcuts",
                    selected = mode == KeyboardBarMode.SHORTCUTS,
                    testTag = "kb_mode_shortcuts",
                    onClick = { onSelectMode(KeyboardBarMode.SHORTCUTS) },
                )
                ModePill(
                    label = "PC",
                    selected = mode == KeyboardBarMode.PC_KEYBOARD,
                    testTag = "kb_mode_pc",
                    onClick = { onSelectMode(KeyboardBarMode.PC_KEYBOARD) },
                )

                Spacer(modifier = Modifier.weight(1f))

                // Quick sticky modifier pills accessible even in Input mode
                if (mode == KeyboardBarMode.INPUT) {
                    listOf(PcModifierKey.CTRL, PcModifierKey.ALT, PcModifierKey.WIN).forEach { mod ->
                        val st = stickyModifiers[mod] ?: StickyModifierState.OFF
                        StickyMiniChip(
                            label = mod.label,
                            state = st,
                            onClick = { onModifierTapped(mod) },
                        )
                    }
                }

                IconButton(
                    onClick = onDismiss,
                    modifier = Modifier
                        .size(28.dp)
                        .testTag("kb_dismiss_btn"),
                ) {
                    Icon(
                        imageVector = Icons.Outlined.KeyboardHide,
                        contentDescription = "Hide keyboard bar",
                        tint = VersyxColors.TextMuted,
                        modifier = Modifier.size(18.dp),
                    )
                }
            }

            HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)

            when (mode) {
                KeyboardBarMode.INPUT -> {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 10.dp, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .background(VersyxColors.Input, RoundedCornerShape(VersyxRadius.Control))
                                .padding(horizontal = 10.dp, vertical = 7.dp),
                        ) {
                            BasicTextField(
                                value = textFieldValue,
                                onValueChange = { updated ->
                                    val activeMods = stickyModifiers
                                        .filterValues { it != StickyModifierState.OFF }
                                        .keys
                                        .map { it.keyName }
                                    val res = imeEngine.processChange(updated, activeMods)
                                    textFieldValue = res.nextFieldValue
                                    composingPreview = res.composingPreview
                                    res.events.forEach { ev ->
                                        when (ev) {
                                            is ImeActionEvent.UnicodeText -> onTypeUnicode(ev.text)
                                            is ImeActionEvent.Backspace -> onSendBackspace(ev.count)
                                            ImeActionEvent.Enter -> onSendEnter()
                                            is ImeActionEvent.Hotkey -> {
                                                // Sticky modifiers are already held down via onModifierTapped;
                                                // dispatch only the base key so ARMED one-shot modifiers release
                                                // cleanly while double-tapped LOCKED modifiers remain held.
                                                val baseKey = ev.keys.lastOrNull()
                                                if (baseKey != null) {
                                                    onPcKeyTapped(baseKey)
                                                }
                                            }
                                        }
                                    }
                                },
                                textStyle = MaterialTheme.typography.bodyMedium.copy(color = VersyxColors.TextPrimary),
                                cursorBrush = SolidColor(VersyxColors.AccentLive),
                                singleLine = true,
                                keyboardOptions = KeyboardOptions(
                                    imeAction = ImeAction.Send,
                                    autoCorrectEnabled = false,
                                ),
                                keyboardActions = KeyboardActions(
                                    onSend = {
                                        onSendEnter()
                                        textFieldValue = imeEngine.reset()
                                        composingPreview = ""
                                    },
                                ),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .focusRequester(focusRequester)
                                    .testTag("kb_ime_input"),
                            )
                            if (composingPreview.isEmpty() && textFieldValue.text == ImeTextDiffEngine.SENTINEL) {
                                Text(
                                    text = "Type on Android IME (Latin / Cyrillic / CJK)…",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = VersyxColors.TextDisabled,
                                )
                            }
                        }
                        if (composingPreview.isNotEmpty()) {
                            Text(
                                text = "IME: $composingPreview",
                                style = VersyxMonoStyles.MicroBadge,
                                color = VersyxColors.AccentInfo,
                            )
                        }
                    }
                }

                KeyboardBarMode.SHORTCUTS -> {
                    val splitPoint = (keyDeck.size + 1) / 2
                    val row1 = keyDeck.take(splitPoint)
                    val row2 = keyDeck.drop(splitPoint)
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 8.dp, vertical = 10.dp)
                            .testTag("kb_shortcuts_panel"),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        ShortcutStripRow(items = row1, onSendHotkey = onSendHotkey)
                        if (row2.isNotEmpty()) {
                            ShortcutStripRow(items = row2, onSendHotkey = onSendHotkey)
                        }
                    }
                }

                KeyboardBarMode.PC_KEYBOARD -> {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 4.dp, vertical = 6.dp)
                            .testTag("kb_pc_panel"),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        // Scrollable Function + Nav strip (Esc, F1-F12, PrtSc, Ins, Del, Home, End, PgUp, PgDn)
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .horizontalScroll(rememberScrollState()),
                            horizontalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            PcKeyboardRows.functionStrip.forEach { cap ->
                                PcKeyButton(
                                    cap = cap,
                                    modifierState = StickyModifierState.OFF,
                                    onClick = { onPcKeyTapped(cap.keyName) },
                                    modifier = Modifier.width(46.dp),
                                )
                            }
                        }

                        PcKeyRow(
                            caps = PcKeyboardRows.rowNumbers,
                            stickyModifiers = stickyModifiers,
                            onModifierTapped = onModifierTapped,
                            onPcKeyTapped = onPcKeyTapped,
                        )
                        PcKeyRow(
                            caps = PcKeyboardRows.rowTopAlpha,
                            stickyModifiers = stickyModifiers,
                            onModifierTapped = onModifierTapped,
                            onPcKeyTapped = onPcKeyTapped,
                        )
                        PcKeyRow(
                            caps = PcKeyboardRows.rowHomeAlpha,
                            stickyModifiers = stickyModifiers,
                            onModifierTapped = onModifierTapped,
                            onPcKeyTapped = onPcKeyTapped,
                        )
                        PcKeyRow(
                            caps = PcKeyboardRows.rowBottomAlpha,
                            stickyModifiers = stickyModifiers,
                            onModifierTapped = onModifierTapped,
                            onPcKeyTapped = onPcKeyTapped,
                        )
                        PcKeyRow(
                            caps = PcKeyboardRows.rowModifiersAndArrows,
                            stickyModifiers = stickyModifiers,
                            onModifierTapped = onModifierTapped,
                            onPcKeyTapped = onPcKeyTapped,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ModePill(
    label: String,
    selected: Boolean,
    testTag: String,
    onClick: () -> Unit,
) {
    Surface(
        shape = RoundedCornerShape(VersyxRadius.Control),
        color = if (selected) VersyxColors.Active else VersyxColors.Card,
        border = BorderStroke(1.dp, if (selected) VersyxColors.TextPrimary else VersyxColors.Hairline),
        modifier = Modifier
            .clickable(onClick = onClick)
            .testTag(testTag),
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            color = if (selected) VersyxColors.TextPrimary else VersyxColors.TextMuted,
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
        )
    }
}

@Composable
private fun StickyMiniChip(
    label: String,
    state: StickyModifierState,
    onClick: () -> Unit,
) {
    val active = state != StickyModifierState.OFF
    Surface(
        shape = RoundedCornerShape(VersyxRadius.Badge),
        color = if (active) VersyxColors.Active else VersyxColors.Card,
        border = BorderStroke(1.dp, if (active) VersyxColors.AccentLive else VersyxColors.Hairline),
        modifier = Modifier.clickable(onClick = onClick),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 6.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            if (state == StickyModifierState.LOCKED) {
                Box(
                    modifier = Modifier
                        .size(5.dp)
                        .clip(CircleShape)
                        .background(VersyxColors.AccentLive),
                )
            }
            Text(
                text = label,
                style = VersyxMonoStyles.MicroBadge,
                color = if (active) VersyxColors.AccentLive else VersyxColors.TextMuted,
            )
        }
    }
}

@Composable
private fun ShortcutStripRow(
    items: List<CustomShortcutButton>,
    onSendHotkey: (List<String>) -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        items.forEach { btn ->
            Surface(
                shape = RoundedCornerShape(VersyxRadius.Control),
                color = VersyxColors.Elevated,
                border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                modifier = Modifier.clickable { onSendHotkey(btn.keys) },
            ) {
                Column(modifier = Modifier.padding(horizontal = 10.dp, vertical = 7.dp)) {
                    Text(btn.label, style = MaterialTheme.typography.labelMedium, color = VersyxColors.TextPrimary)
                    Text(
                        text = btn.keys.joinToString("+"),
                        style = VersyxMonoStyles.MicroBadge,
                        color = VersyxColors.TextMuted,
                    )
                }
            }
        }
    }
}

@Composable
private fun PcKeyRow(
    caps: List<PcKeyCap>,
    stickyModifiers: Map<PcModifierKey, StickyModifierState>,
    onModifierTapped: (PcModifierKey) -> Unit,
    onPcKeyTapped: (String) -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        caps.forEach { cap ->
            val modState = cap.modifier?.let { stickyModifiers[it] } ?: StickyModifierState.OFF
            PcKeyButton(
                cap = cap,
                modifierState = modState,
                onClick = {
                    if (cap.modifier != null) {
                        onModifierTapped(cap.modifier)
                    } else {
                        onPcKeyTapped(cap.keyName)
                    }
                },
                modifier = Modifier.weight(cap.weight),
            )
        }
    }
}

@Composable
private fun PcKeyButton(
    cap: PcKeyCap,
    modifierState: StickyModifierState,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val active = modifierState != StickyModifierState.OFF
    Surface(
        shape = RoundedCornerShape(VersyxRadius.Control),
        color = if (active) VersyxColors.Active else VersyxColors.Elevated,
        border = BorderStroke(1.dp, if (active) VersyxColors.AccentLive else VersyxColors.Hairline),
        modifier = modifier
            .height(34.dp)
            .clickable(onClick = onClick),
    ) {
        Box(contentAlignment = Alignment.Center) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                if (modifierState == StickyModifierState.LOCKED) {
                    Box(
                        modifier = Modifier
                            .size(5.dp)
                            .clip(CircleShape)
                            .background(VersyxColors.AccentLive),
                    )
                }
                Text(
                    text = cap.label,
                    style = VersyxMonoStyles.MicroBadge,
                    color = if (active) VersyxColors.AccentLive else VersyxColors.TextPrimary,
                    maxLines = 1,
                )
            }
        }
    }
}
