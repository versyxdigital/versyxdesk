package digital.versyx.versyxdesk.ui.companion

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.automirrored.outlined.Reply
import androidx.compose.material.icons.automirrored.outlined.Send
import androidx.compose.material.icons.outlined.CallSplit
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.companion.CompanionConversationThreadDto
import digital.versyx.versyxdesk.companion.CompanionCoopBoardDto
import digital.versyx.versyxdesk.companion.CompanionThreadMessageDto
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius

/**
 * Mobile AI Co-Pilot Thread conversation view with message-level Reply, Thread Branching,
 * Multi-Agent Shared Board steering notes, and Playbooks trigger.
 */
@Composable
fun CompanionThreadScreen(
    thread: CompanionConversationThreadDto,
    sessionId: String?,
    coopBoard: CompanionCoopBoardDto?,
    onBack: () -> Unit,
    onSendMessage: (goal: String, replyToMessageId: String?, targetAgentLabel: String?) -> Unit,
    onBranchFromMessage: (messageId: String) -> Unit,
    onPostCoopNote: (sessionId: String, note: String) -> Unit,
    onOpenPlaybooks: () -> Unit,
    modifier: Modifier = Modifier,
) {
    var draft by remember { mutableStateOf("") }
    var replyTarget by remember { mutableStateOf<CompanionThreadMessageDto?>(null) }
    var showBoardPanel by remember { mutableStateOf(false) }
    var boardNoteDraft by remember { mutableStateOf("") }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(VersyxColors.Stage)
            .statusBarsPadding()
            .imePadding()
            .navigationBarsPadding()
            .testTag("companion_thread_screen"),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(VersyxColors.Surface)
                .padding(horizontal = 8.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(onClick = onBack) {
                Icon(Icons.AutoMirrored.Outlined.ArrowBack, contentDescription = "Back", tint = VersyxColors.TextPrimary)
            }
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = thread.title,
                    style = MaterialTheme.typography.titleSmall,
                    color = VersyxColors.TextPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                thread.parentThreadTitle?.let { parent ->
                    Text(
                        text = "Branched from $parent",
                        style = VersyxMonoStyles.MicroBadge,
                        color = VersyxColors.TextMuted,
                    )
                }
            }
            if (sessionId != null) {
                Surface(
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    color = if (showBoardPanel) VersyxColors.Active else VersyxColors.Card,
                    border = BorderStroke(1.dp, VersyxColors.Hairline),
                    modifier = Modifier.clickable { showBoardPanel = !showBoardPanel },
                ) {
                    Text(
                        text = "Board (${coopBoard?.notes?.size ?: 0})",
                        style = VersyxMonoStyles.MicroBadge,
                        color = VersyxColors.TextPrimary,
                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 5.dp),
                    )
                }
            }
            IconButton(onClick = onOpenPlaybooks) {
                Icon(Icons.Outlined.PlayArrow, contentDescription = "Run Playbook", tint = VersyxColors.AccentLive)
            }
        }
        HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)

        // Optional collapsible Shared Board / Steer Agents panel
        if (showBoardPanel && sessionId != null) {
            Surface(
                color = VersyxColors.Elevated,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text("SHARED BOARD · STEER AGENTS", style = VersyxMonoStyles.MicroBadge, color = VersyxColors.TextMuted)
                    val notes = coopBoard?.notes.orEmpty()
                    if (notes.isEmpty()) {
                        Text("No board notes yet.", style = MaterialTheme.typography.bodySmall, color = VersyxColors.TextMuted)
                    } else {
                        notes.takeLast(5).forEach { note ->
                            Text(
                                text = "${note.authorLabel}: ${note.message}",
                                style = MaterialTheme.typography.bodySmall,
                                color = VersyxColors.TextSecondary,
                            )
                        }
                    }
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        OutlinedTextField(
                            value = boardNoteDraft,
                            onValueChange = { boardNoteDraft = it },
                            placeholder = { Text("Post steering note…") },
                            singleLine = true,
                            modifier = Modifier.weight(1f),
                        )
                        IconButton(
                            onClick = {
                                val trimmed = boardNoteDraft.trim()
                                if (trimmed.isNotEmpty()) {
                                    onPostCoopNote(sessionId, trimmed)
                                    boardNoteDraft = ""
                                }
                            },
                        ) {
                            Icon(Icons.AutoMirrored.Outlined.Send, contentDescription = "Post note", tint = VersyxColors.AccentLive)
                        }
                    }
                }
            }
            HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)
        }

        LazyColumn(
            modifier = Modifier.weight(1f).fillMaxWidth(),
            contentPadding = PaddingValues(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            items(thread.messages, key = { it.id }) { msg ->
                val isUser = msg.role.equals("user", ignoreCase = true)
                Surface(
                    shape = RoundedCornerShape(VersyxRadius.Card),
                    color = if (isUser) VersyxColors.Elevated else VersyxColors.Card,
                    border = BorderStroke(1.dp, VersyxColors.Hairline),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = if (isUser) "YOU" else (msg.agentLabel ?: "CO-PILOT"),
                                style = VersyxMonoStyles.MicroBadge,
                                color = if (isUser) VersyxColors.TextSecondary else VersyxColors.AccentLive,
                                modifier = Modifier.weight(1f),
                            )
                            IconButton(
                                onClick = { replyTarget = msg },
                                modifier = Modifier.size(24.dp),
                            ) {
                                Icon(Icons.AutoMirrored.Outlined.Reply, contentDescription = "Reply", tint = VersyxColors.TextMuted, modifier = Modifier.size(15.dp))
                            }
                            IconButton(
                                onClick = { onBranchFromMessage(msg.id) },
                                modifier = Modifier.size(24.dp),
                            ) {
                                Icon(Icons.Outlined.CallSplit, contentDescription = "Branch thread", tint = VersyxColors.TextMuted, modifier = Modifier.size(15.dp))
                            }
                        }
                        msg.replyQuotePreview?.let { quote ->
                            Text(
                                text = "↳ $quote",
                                style = MaterialTheme.typography.bodySmall,
                                color = VersyxColors.TextMuted,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        Text(
                            text = msg.content,
                            style = MaterialTheme.typography.bodyMedium,
                            color = VersyxColors.TextPrimary,
                        )
                    }
                }
            }
        }

        // Reply banner if replying to a specific message
        replyTarget?.let { target ->
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(VersyxColors.Elevated)
                    .padding(horizontal = 12.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "Replying to: ${target.content.take(48)}",
                    style = MaterialTheme.typography.bodySmall,
                    color = VersyxColors.TextSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                IconButton(onClick = { replyTarget = null }, modifier = Modifier.size(22.dp)) {
                    Icon(Icons.Outlined.Close, contentDescription = "Cancel reply", tint = VersyxColors.TextMuted, modifier = Modifier.size(14.dp))
                }
            }
        }

        HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(VersyxColors.Surface)
                .padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            OutlinedTextField(
                value = draft,
                onValueChange = { draft = it },
                placeholder = { Text("Send goal to Co-Pilot…") },
                singleLine = true,
                modifier = Modifier.weight(1f),
            )
            IconButton(
                onClick = {
                    val text = draft.trim()
                    if (text.isNotEmpty()) {
                        onSendMessage(text, replyTarget?.id, replyTarget?.agentLabel)
                        draft = ""
                        replyTarget = null
                    }
                },
            ) {
                Icon(Icons.AutoMirrored.Outlined.Send, contentDescription = "Send", tint = VersyxColors.TextPrimary)
            }
        }
        Spacer(modifier = Modifier.height(2.dp))
    }
}
