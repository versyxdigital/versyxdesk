package digital.versyx.versyxdesk.ui.session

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
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.core.RemoteShellKind
import digital.versyx.versyxdesk.core.TerminalRowInfo
import digital.versyx.versyxdesk.core.TerminalSnapshotInfo
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius

/**
 * Opt-in Owner-only Integrated Remote Shell (`0x3B`–`0x4A` ConPTY) bottom sheet rendered using
 * `versyxdesk-mobile-core`'s pure-Rust VT100/ANSI `MobileTerminalEmulator` (`16/256/24-bit SGR`
 * styled `AnnotatedString`), shell-kind switcher, and touch-friendly control-key accessory strip.
 * Strictly NEVER logs commands or shell output.
 */
@Composable
fun RemoteShellDrawer(
    shellOpen: Boolean,
    shellAllowed: Boolean,
    activeKind: RemoteShellKind,
    shellLabel: String?,
    statusMessage: String?,
    snapshot: TerminalSnapshotInfo?,
    onOpenShell: (RemoteShellKind) -> Unit,
    onCloseShell: () -> Unit,
    onSendLine: (String) -> Unit,
    onSendControlKey: (key: String, ctrl: Boolean) -> Unit,
    onCopyPlainText: () -> Unit,
    onClearTerminal: () -> Unit,
    onDismiss: () -> Unit,
) {
    var commandLine by remember { mutableStateOf("") }

    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = VersyxColors.Surface,
        contentColor = VersyxColors.TextPrimary,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .imePadding()
                .navigationBarsPadding()
                .padding(horizontal = 16.dp, vertical = 10.dp)
                .testTag("remote_shell_drawer"),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    text = shellLabel ?: L10n.string("mobile.session.remote_shell", "Remote Shell"),
                    style = MaterialTheme.typography.titleSmall,
                    color = VersyxColors.TextPrimary,
                    modifier = Modifier.weight(1f),
                )
                if (shellOpen) {
                    ShellChip(label = L10n.string("common.copy", "Copy"), onClick = onCopyPlainText)
                    ShellChip(label = L10n.string("common.clear", "Clear"), onClick = onClearTerminal)
                    ShellChip(label = L10n.string("common.close", "Close"), accent = VersyxColors.AccentError, onClick = onCloseShell)
                }
            }

            if (!shellAllowed) {
                Text(
                    text = statusMessage ?: L10n.string("mobile.session.shell_disabled", "Remote Shell disabled by host."),
                    style = MaterialTheme.typography.bodySmall,
                    color = VersyxColors.TextMuted,
                )
            } else {
                // Shell selector pills
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    RemoteShellKind.entries.forEach { kind ->
                        val active = shellOpen && kind == activeKind
                        ShellChip(
                            label = kind.label(),
                            accent = if (active) VersyxColors.AccentLive else null,
                            onClick = { onOpenShell(kind) },
                        )
                    }
                }

                // ANSI-styled terminal viewport
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(230.dp)
                        .background(VersyxColors.Stage, RoundedCornerShape(VersyxRadius.Control))
                        .padding(8.dp)
                        .verticalScroll(rememberScrollState()),
                ) {
                    val annotated = remember(snapshot) {
                        buildTerminalAnnotatedString(snapshot?.visibleRows.orEmpty())
                    }
                    Text(
                        text = if (annotated.isEmpty()) {
                            AnnotatedString(statusMessage ?: "Select PowerShell or Command Prompt above to start a remote shell.")
                        } else {
                            annotated
                        },
                        style = VersyxMonoStyles.Terminal,
                        color = VersyxColors.TextPrimary,
                    )
                }

                // Touch-friendly terminal accessory strip
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    ShellChip("Ctrl+C", accent = VersyxColors.AccentWarning) { onSendControlKey("c", true) }
                    ShellChip("Ctrl+D") { onSendControlKey("d", true) }
                    ShellChip("Tab") { onSendControlKey("tab", false) }
                    ShellChip("Esc") { onSendControlKey("escape", false) }
                    ShellChip("↑") { onSendControlKey("up", false) }
                    ShellChip("↓") { onSendControlKey("down", false) }
                    ShellChip("←") { onSendControlKey("left", false) }
                    ShellChip("→") { onSendControlKey("right", false) }
                }

                HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)

                // Command input bar (IME safe)
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    OutlinedTextField(
                        value = commandLine,
                        onValueChange = { commandLine = it },
                        placeholder = {
                            Text(
                                L10n.string("mobile.session.shell_placeholder", "Type command…"),
                                style = VersyxMonoStyles.Terminal,
                                color = VersyxColors.TextMuted,
                            )
                        },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                        keyboardActions = KeyboardActions(
                            onSend = {
                                if (shellOpen) {
                                    onSendLine(commandLine)
                                    commandLine = ""
                                }
                            },
                        ),
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        colors = OutlinedTextFieldDefaults.colors(
                            focusedBorderColor = VersyxColors.HairlineStrong,
                            unfocusedBorderColor = VersyxColors.Hairline,
                            focusedContainerColor = VersyxColors.Input,
                            unfocusedContainerColor = VersyxColors.Input,
                            focusedTextColor = VersyxColors.TextPrimary,
                            unfocusedTextColor = VersyxColors.TextPrimary,
                        ),
                        modifier = Modifier
                            .weight(1f)
                            .testTag("shell_command_input"),
                    )
                    ShellChip(
                        label = L10n.string("common.send", "Send"),
                        accent = VersyxColors.AccentLive,
                        onClick = {
                            if (shellOpen) {
                                onSendLine(commandLine)
                                commandLine = ""
                            } else {
                                onOpenShell(activeKind)
                            }
                        },
                    )
                }
            }
            Spacer(modifier = Modifier.height(6.dp))
        }
    }
}

@Composable
private fun ShellChip(
    label: String,
    accent: Color? = null,
    onClick: () -> Unit,
) {
    Surface(
        shape = RoundedCornerShape(VersyxRadius.Control),
        color = VersyxColors.Card,
        border = BorderStroke(1.dp, accent ?: VersyxColors.Hairline),
        modifier = Modifier.clickable(onClick = onClick),
    ) {
        Text(
            text = label,
            style = VersyxMonoStyles.MicroBadge,
            color = accent ?: VersyxColors.TextPrimary,
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
        )
    }
}

internal fun buildTerminalAnnotatedString(rows: List<TerminalRowInfo>): AnnotatedString =
    buildAnnotatedString {
        rows.forEachIndexed { rowIdx, row ->
            val lineStart = length
            val text = row.text
            append(text)
            val utf8Bytes = text.toByteArray(Charsets.UTF_8)
            row.runs.forEach { run ->
                val startChar = utf8ByteOffsetToCharIndex(text, utf8Bytes, run.startByte)
                val endChar = utf8ByteOffsetToCharIndex(text, utf8Bytes, run.endByte)
                if (endChar > startChar) {
                    val fg = Color((0xFF000000L or (run.fgRgb.toLong() and 0x00FFFFFFL)))
                    val bg = run.bgRgb?.let { Color((0xFF000000L or (it.toLong() and 0x00FFFFFFL))) }
                        ?: Color.Unspecified
                    addStyle(
                        style = SpanStyle(
                            color = if (run.dim) fg.copy(alpha = 0.65f) else fg,
                            background = bg,
                            fontWeight = if (run.bold) FontWeight.Bold else FontWeight.Normal,
                            fontStyle = if (run.italic) FontStyle.Italic else FontStyle.Normal,
                            textDecoration = if (run.underline) TextDecoration.Underline else TextDecoration.None,
                        ),
                        start = lineStart + startChar,
                        end = lineStart + endChar,
                    )
                }
            }
            if (rowIdx < rows.lastIndex) {
                append('\n')
            }
        }
    }

private fun utf8ByteOffsetToCharIndex(text: String, utf8Bytes: ByteArray, byteOffset: Int): Int {
    if (byteOffset <= 0) return 0
    if (byteOffset >= utf8Bytes.size) return text.length
    var bytesSeen = 0
    var i = 0
    while (i < text.length && bytesSeen < byteOffset) {
        val cp = Character.codePointAt(text, i)
        bytesSeen += when {
            cp <= 0x7F -> 1
            cp <= 0x7FF -> 2
            cp <= 0xFFFF -> 3
            else -> 4
        }
        i += Character.charCount(cp)
    }
    return i.coerceIn(0, text.length)
}
