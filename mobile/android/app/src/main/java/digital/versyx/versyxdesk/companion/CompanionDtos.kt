package digital.versyx.versyxdesk.companion

import digital.versyx.versyxdesk.core.CompanionApprovalKind
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

val CompanionJson: Json = Json {
    ignoreUnknownKeys = true
    isLenient = true
    coerceInputValues = true
    encodeDefaults = false
}

@Serializable
data class CompanionHostDto(
    val id: String,
    val name: String,
    val protocol: String = "native",
    val tags: List<String> = emptyList(),
    val activeSessionIds: List<String> = emptyList(),
    val connected: Boolean = false,
)

@Serializable
data class CompanionLeaseHolderDto(
    val runId: String = "",
    val agentLabel: String = "",
    val agentColor: String? = null,
)

@Serializable
data class CompanionSessionDto(
    val sessionId: String,
    val hostId: String,
    val hostName: String,
    val protocol: String = "native",
    val connected: Boolean = false,
    val width: Int = 1280,
    val height: Int = 720,
    val controlMode: String = "shared",
    val mcpApprovalMode: String = "confirm",
    val activeTransport: String? = null,
    val activeAgentRunCount: Int = 0,
    val pendingApprovalCount: Int = 0,
    val activeLeaseHolder: CompanionLeaseHolderDto? = null,
    val watcherCount: Int = 0,
)

@Serializable
data class ActionPreviewMetaDto(
    val willSubmit: Boolean = false,
    val hasNewline: Boolean = false,
    val hotkeyHasUnrecognizedKey: Boolean = false,
    val truncatedTextChars: Int? = null,
    val truncatedHotkeyCount: Int? = null,
)

@Serializable
data class CompanionApprovalDto(
    val kind: String = "agent_step",
    val sessionId: String = "",
    val hostId: String = "",
    val hostName: String = "",
    val itemId: String = "",
    val runId: String? = null,
    val agentLabel: String? = null,
    val agentColor: String? = null,
    val label: String = "",
    val actionSummary: String = "",
    val timestamp: String = "",
    val desktopWidth: Int = 1280,
    val desktopHeight: Int = 720,
    val action: JsonObject? = null,
    val actionMeta: ActionPreviewMetaDto? = null,
    val guardrailViolation: String? = null,
    val snapshotPath: String = "",
) {
    fun approvalKind(): CompanionApprovalKind =
        if (kind.equals("mcp_call", ignoreCase = true) || kind.equals("mcpCall", ignoreCase = true)) {
            CompanionApprovalKind.MCP_CALL
        } else {
            CompanionApprovalKind.AGENT_STEP
        }

    /** Extracts Ghost Action Preview overlay geometry from the sanitized `DesktopAction` JSON. */
    fun extractGhostGeometry(): GhostPreviewGeometry? {
        val obj = action ?: return null
        val type = obj["type"]?.jsonPrimitive?.contentOrNull ?: return null
        return when (type) {
            "click", "double_click", "right_click", "move_mouse", "scroll" -> {
                val x = obj["x"]?.jsonPrimitive?.intOrNull ?: return null
                val y = obj["y"]?.jsonPrimitive?.intOrNull ?: return null
                GhostPreviewGeometry.Point(x = x, y = y, actionType = type)
            }
            "drag" -> {
                val fx = obj["fromX"]?.jsonPrimitive?.intOrNull ?: return null
                val fy = obj["fromY"]?.jsonPrimitive?.intOrNull ?: return null
                val tx = obj["toX"]?.jsonPrimitive?.intOrNull ?: return null
                val ty = obj["toY"]?.jsonPrimitive?.intOrNull ?: return null
                GhostPreviewGeometry.Drag(fromX = fx, fromY = fy, toX = tx, toY = ty)
            }
            "type_text" -> {
                val text = obj["text"]?.jsonPrimitive?.contentOrNull.orEmpty()
                GhostPreviewGeometry.BadgeOnly(
                    badgeText = if (actionMeta?.willSubmit == true) "TYPE + SUBMIT: $text" else "TYPE: $text",
                    isSubmit = actionMeta?.willSubmit == true,
                )
            }
            "hotkey" -> {
                val keys = obj["keys"]?.jsonArray?.mapNotNull { it.jsonPrimitive.contentOrNull }.orEmpty()
                GhostPreviewGeometry.BadgeOnly(
                    badgeText = "HOTKEY: ${keys.joinToString("+") { it.uppercase() }}",
                    isSubmit = actionMeta?.willSubmit == true,
                )
            }
            "press_key" -> {
                val key = obj["key"]?.jsonPrimitive?.contentOrNull.orEmpty()
                GhostPreviewGeometry.BadgeOnly(
                    badgeText = "KEY: ${key.uppercase()}",
                    isSubmit = actionMeta?.willSubmit == true,
                )
            }
            else -> null
        }
    }
}

sealed class GhostPreviewGeometry {
    data class Point(val x: Int, val y: Int, val actionType: String) : GhostPreviewGeometry()
    data class Drag(val fromX: Int, val fromY: Int, val toX: Int, val toY: Int) : GhostPreviewGeometry()
    data class BadgeOnly(val badgeText: String, val isSubmit: Boolean) : GhostPreviewGeometry()
}

@Serializable
data class CompanionAgentStepDto(
    val id: String = "",
    val stepNumber: Int = 0,
    val timestamp: String = "",
    val status: String = "",
    val thought: String? = null,
    val assistantText: String? = null,
    val actionSummary: String? = null,
    val error: String? = null,
)

@Serializable
data class CompanionAgentRunDto(
    val runId: String = "",
    val sessionId: String = "",
    val goal: String = "",
    val provider: String = "",
    val model: String = "",
    val autonomyMode: String = "confirm",
    val maxSteps: Int = 25,
    val status: String = "running",
    val startedAt: String = "",
    val endedAt: String? = null,
    val finalSummary: String? = null,
    val error: String? = null,
    val steps: List<CompanionAgentStepDto> = emptyList(),
    val pendingApprovalStepId: String? = null,
    val parentRunId: String? = null,
    val agentLabel: String? = null,
    val agentColor: String? = null,
)

@Serializable
data class CompanionWatcherAlertDto(
    val alertId: String = "",
    val watcherId: String = "",
    val watcherName: String = "",
    val sessionId: String = "",
    val hostId: String = "",
    val hostName: String = "",
    val summary: String = "",
    val ocrSnippet: String? = null,
    val timestamp: String = "",
)

@Serializable
data class CompanionSummaryDto(
    val desktopVersion: String = "",
    val desktopName: String = "",
    val vaultLocked: Boolean = false,
    val hosts: List<CompanionHostDto> = emptyList(),
    val sessions: List<CompanionSessionDto> = emptyList(),
    val activeRuns: List<CompanionAgentRunDto> = emptyList(),
    val pendingApprovals: List<CompanionApprovalDto> = emptyList(),
    val recentAlerts: List<CompanionWatcherAlertDto> = emptyList(),
)

@Serializable
data class CompanionThreadSummaryDto(
    val id: String,
    val hostId: String,
    val title: String,
    val titleEdited: Boolean = false,
    val createdAt: String = "",
    val updatedAt: String = "",
    val parentThreadId: String? = null,
    val parentMessageId: String? = null,
    val parentThreadTitle: String? = null,
    val archived: Boolean = false,
    val messageCount: Int = 0,
    val lastMessagePreview: String? = null,
)

@Serializable
data class CompanionThreadMessageDto(
    val id: String,
    val threadId: String = "",
    val role: String = "user",
    val content: String = "",
    val createdAt: String = "",
    val replyToMessageId: String? = null,
    val replyQuotePreview: String? = null,
    val targetAgentLabel: String? = null,
    val runId: String? = null,
    val agentLabel: String? = null,
    val agentColor: String? = null,
)

@Serializable
data class CompanionConversationThreadDto(
    val id: String,
    val hostId: String,
    val title: String,
    val titleEdited: Boolean = false,
    val createdAt: String = "",
    val updatedAt: String = "",
    val parentThreadId: String? = null,
    val parentMessageId: String? = null,
    val parentThreadTitle: String? = null,
    val archived: Boolean = false,
    val messages: List<CompanionThreadMessageDto> = emptyList(),
)

@Serializable
data class CompanionPlaybookParamDto(
    val name: String,
    val label: String? = null,
    val description: String? = null,
    val defaultValue: String? = null,
    val required: Boolean = true,
    val secret: Boolean = false,
)

@Serializable
data class CompanionPlaybookDto(
    val id: String,
    val name: String,
    val description: String? = null,
    val hostId: String? = null,
    val tags: List<String> = emptyList(),
    val params: List<CompanionPlaybookParamDto> = emptyList(),
    val kind: JsonElement? = null,
    val builtin: Boolean = false,
)

@Serializable
data class CompanionCoopBoardEntryDto(
    val id: String = "",
    val runId: String? = null,
    val authorLabel: String = "",
    val authorColor: String = "#9A9A9A",
    val kind: String = "note",
    val target: String? = null,
    val message: String = "",
    val timestamp: String = "",
)

@Serializable
data class CompanionCoopClaimDto(
    val targetKey: String = "",
    val runId: String = "",
    val agentLabel: String = "",
    val agentColor: String = "#9A9A9A",
    val claimedAt: String = "",
)

@Serializable
data class CompanionCoopBoardDto(
    val notes: List<CompanionCoopBoardEntryDto> = emptyList(),
    val claims: List<CompanionCoopClaimDto> = emptyList(),
    val recentPeerActions: List<String> = emptyList(),
)

@Serializable
data class CompanionCoopSnapshotDto(
    val inputEpoch: Long = 0L,
    val revision: Long = 0L,
    val board: CompanionCoopBoardDto = CompanionCoopBoardDto(),
)

@Serializable
data class CompanionThreadsEnvelope(
    val threads: List<CompanionThreadSummaryDto> = emptyList(),
)

@Serializable
data class CompanionThreadEnvelope(
    val thread: CompanionConversationThreadDto,
)

@Serializable
data class CompanionPlaybooksEnvelope(
    val playbooks: List<CompanionPlaybookDto> = emptyList(),
)

@Serializable
data class CompanionApprovalsEnvelope(
    val count: Int = 0,
    val approvals: List<CompanionApprovalDto> = emptyList(),
)

@Serializable
data class CompanionSendMessageRequestDto(
    val sessionId: String? = null,
    val goal: String,
    val replyToMessageId: String? = null,
    val targetAgentLabel: String? = null,
    val autonomyMode: String? = null,
)

@Serializable
data class CompanionRunPlaybookRequestDto(
    val sessionId: String? = null,
    val threadId: String? = null,
    val params: Map<String, String> = emptyMap(),
    val autonomyMode: String? = null,
    val allowCrossHost: Boolean = false,
) {
    override fun toString(): String =
        "CompanionRunPlaybookRequestDto(sessionId=$sessionId, threadId=$threadId, " +
            "paramKeys=${params.keys}, autonomyMode=$autonomyMode)"
}

@Serializable
data class CompanionTakeOverResponseDto(
    val ok: Boolean = false,
    val controlMode: String = "human",
    val inputEpoch: Long = 0L,
)

@Serializable
data class CompanionWsHelloDto(
    val sessions: List<CompanionSessionDto> = emptyList(),
    val activeRuns: List<CompanionAgentRunDto> = emptyList(),
    val pendingApprovals: List<CompanionApprovalDto> = emptyList(),
    val recentAlerts: List<CompanionWatcherAlertDto> = emptyList(),
)

@Serializable
data class CompanionWsApprovalsDto(
    val approvals: List<CompanionApprovalDto> = emptyList(),
)

@Serializable
data class CompanionWsRunUpdateDto(
    val sessionId: String = "",
    val run: CompanionAgentRunDto,
)

@Serializable
data class CompanionWsBoardUpdateDto(
    val sessionId: String = "",
    val board: CompanionCoopBoardDto,
)

@Serializable
data class CompanionWsWatcherAlertDto(
    val sessionId: String = "",
    val alert: CompanionWatcherAlertDto,
)

@Serializable
data class CompanionWsThreadUpdatedDto(
    val thread: CompanionThreadSummaryDto,
    val latestMessage: CompanionThreadMessageDto? = null,
)

@Serializable
data class CompanionWsBridgeDisconnectDto(
    @SerialName("reason") val reason: String = "",
)
