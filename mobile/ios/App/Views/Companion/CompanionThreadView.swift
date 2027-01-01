import SwiftUI
import UIKit
import VersyxDeskLogic

/// Per-host AI Co-Pilot conversation thread view supporting live streaming agent updates,
/// Markdown output rendering, quote-reply, thread branching, inline Stop control, and clear
/// error surfacing (never discarding draft text on send failure).
struct CompanionThreadView: View {
    @ObservedObject var companionStore: CompanionStore
    let initialThreadId: String

    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var currentThreadId: String
    @State private var draftGoal: String = ""
    @State private var replyToMessage: CompanionMessageDTO?
    @State private var isSending: Bool = false
    @State private var sendError: String?

    init(companionStore: CompanionStore, threadId: String) {
        self.companionStore = companionStore
        self.initialThreadId = threadId
        _currentThreadId = State(initialValue: threadId)
    }

    private var threadDetail: CompanionThreadDetailDTO? {
        guard let detail = companionStore.activeThread, detail.id == currentThreadId else { return nil }
        return detail
    }

    private var matchingSessionId: String? {
        guard let detail = threadDetail else { return nil }
        return companionStore.sessionId(forHostId: detail.hostId)
    }

    private var hostDisplayName: String? {
        guard let detail = threadDetail else { return nil }
        return companionStore.hostName(forHostId: detail.hostId)
    }

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                if let detail = threadDetail {
                    if matchingSessionId == nil {
                        noLiveSessionBanner(hostName: hostDisplayName ?? l10n.tr(.companionThisPc, fallback: "this PC"))
                    }

                    if let err = sendError {
                        inlineErrorBanner(err)
                    }

                    if detail.messages.isEmpty {
                        emptyThreadView(hostName: hostDisplayName)
                    } else {
                        ScrollViewReader { proxy in
                            ScrollView {
                                LazyVStack(alignment: .leading, spacing: 14) {
                                    ForEach(detail.messages) { msg in
                                        messageBubble(msg)
                                            .id(msg.id)
                                    }
                                }
                                .padding(.horizontal, 16)
                                .padding(.vertical, 14)
                            }
                            .onChange(of: detail.messages) { _, msgs in
                                if let last = msgs.last {
                                    withAnimation(.easeOut(duration: 0.2)) {
                                        proxy.scrollTo(last.id, anchor: .bottom)
                                    }
                                }
                            }
                        }
                    }
                } else {
                    Spacer()
                    ProgressView()
                    Spacer()
                }

                Divider()

                if let reply = replyToMessage {
                    HStack(spacing: 8) {
                        Image(systemName: "arrowshape.turn.up.left")
                            .font(.caption)
                            .foregroundStyle(VersyxTheme.liveGreen)
                        Text(l10n.trFmt(.companionReplyingTo, fallback: "Replying to: {preview}", args: [("preview", String(reply.content.prefix(64)))]))
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                        Spacer()
                        Button {
                            replyToMessage = nil
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .font(.subheadline)
                                .foregroundStyle(.tertiary)
                        }
                        .buttonStyle(.plain)
                    }
                    .padding(.horizontal, 16)
                    .padding(.vertical, 8)
                    .background(VersyxTheme.groupedBackground)
                }

                HStack(alignment: .bottom, spacing: 10) {
                    TextField(l10n.tr(.companionAskPlaceholder, fallback: "Ask AI Co-Pilot…"), text: $draftGoal, axis: .vertical)
                        .lineLimit(1...5)
                        .font(.body)
                        .foregroundStyle(.primary)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 10)
                        .background(
                            RoundedRectangle(cornerRadius: 20, style: .continuous)
                                .fill(VersyxTheme.groupedBackground)
                        )

                    Button {
                        sendGoal()
                    } label: {
                        Group {
                            if isSending {
                                ProgressView()
                                    .tint(.white)
                            } else {
                                Image(systemName: "arrow.up")
                                    .font(.system(size: 15, weight: .semibold))
                                    .foregroundStyle(.white)
                            }
                        }
                        .frame(width: 36, height: 36)
                        .background(
                            Circle().fill(canSend ? Color.accentColor : Color(uiColor: .systemGray4))
                        )
                    }
                    .buttonStyle(.plain)
                    .disabled(!canSend)
                    .accessibilityLabel(l10n.tr(.companionSendMessage, fallback: "Send message"))
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
                .background(VersyxTheme.stage)
            }
            .background(VersyxTheme.stage)
            .versyxKeyboardDismissBar(dismissLabel: l10n.tr(.sessionShellDismissKeyboard, fallback: "Dismiss keyboard"))
            .navigationTitle(threadDetail?.title ?? l10n.tr(.companionThreadDefaultTitle, fallback: "Thread"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(l10n.common(.done, fallback: "Done")) { dismiss() }
                }
            }
        }
        .preferredColorScheme(.dark)
        .task(id: currentThreadId) {
            sendError = nil
            await companionStore.loadThread(threadId: currentThreadId)
        }
        .onChange(of: companionStore.connectionState) { _, next in
            if next.isVaultLocked { dismiss() }
        }
        .onChange(of: vault.isLocked) { _, locked in
            if locked { dismiss() }
        }
        .overlay {
            if vault.isLocked || vault.isAppPrivacyVeilActive {
                VersyxTheme.stage.ignoresSafeArea()
            }
        }
    }

    private var canSend: Bool {
        !isSending
            && matchingSessionId != nil
            && !draftGoal.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private func noLiveSessionBanner(hostName: String) -> some View {
        HStack(spacing: 10) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(VersyxTheme.warningAmber)
            Text(l10n.trFmt(.companionThreadNoSessionBanner, fallback: "Connect to {host} in VersyxDesk on your PC to send instructions in this thread.", args: [("host", hostName)]))
                .font(.footnote)
                .foregroundStyle(.secondary)
            Spacer()
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(VersyxTheme.groupedBackground)
    }

    private func inlineErrorBanner(_ message: String) -> some View {
        HStack(spacing: 10) {
            Image(systemName: "exclamationmark.circle.fill")
                .foregroundStyle(VersyxTheme.errorRed)
            Text(message)
                .font(.footnote)
                .foregroundStyle(.primary)
            Spacer()
            Button {
                sendError = nil
            } label: {
                Image(systemName: "xmark")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(VersyxTheme.groupedBackground)
    }

    private func emptyThreadView(hostName: String?) -> some View {
        VStack(spacing: 10) {
            Spacer()
            Image(systemName: "sparkles")
                .font(.system(size: 34, weight: .light))
                .foregroundStyle(.secondary)
            Text(
                hostName.map { l10n.trFmt(.companionThreadReadyHost, fallback: "Ready to help on {host}", args: [("host", $0)]) }
                    ?? l10n.tr(.companionThreadEmptyTitle, fallback: "Start a conversation")
            )
                .font(.headline)
                .foregroundStyle(.primary)
            Text(l10n.tr(.companionThreadEmptySubtitle, fallback: "Type an instruction below to run an AI agent on your connected desktop session."))
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .padding(.horizontal, 32)
            Spacer()
        }
        .frame(maxWidth: .infinity)
    }

    private func liveRun(for msg: CompanionMessageDTO) -> CompanionAgentRunDTO? {
        guard let runId = msg.runId else { return nil }
        return companionStore.activeRuns.first(where: { $0.runId == runId })
    }

    private func messageBubble(_ msg: CompanionMessageDTO) -> some View {
        let isUser = msg.role.lowercased() == "user"
        let activeRun = isUser ? nil : liveRun(for: msg)
        let isRunning = !isUser && ((activeRun?.isLive == true) || (msg.executionSummary?.isLive == true))
        let trimmedContent = msg.content.trimmingCharacters(in: .whitespacesAndNewlines)

        return VStack(alignment: isUser ? .trailing : .leading, spacing: 5) {
            HStack(spacing: 6) {
                Text(msg.agentLabel ?? (isUser ? l10n.tr(.companionRoleYou, fallback: "You") : l10n.tr(.navCompanion, fallback: "Co-Pilot")))
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(isUser ? .secondary : VersyxTheme.liveGreen)
                if let model = msg.model, !model.isEmpty {
                    Text(model)
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                }
            }

            if let quote = msg.replyQuotePreview, !quote.isEmpty {
                Text("↳ \(quote)")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }

            VStack(alignment: .leading, spacing: 8) {
                if !trimmedContent.isEmpty {
                    if isUser {
                        markdownText(trimmedContent)
                            .font(.subheadline)
                            .foregroundStyle(.primary)
                            .textSelection(.enabled)
                    } else {
                        MarkdownMessageView(markdown: trimmedContent)
                    }
                }

                if isRunning {
                    HStack(spacing: 8) {
                        ProgressView()
                            .controlSize(.small)
                        VStack(alignment: .leading, spacing: 2) {
                            let stepCount = activeRun?.stepCount ?? Int(msg.executionSummary?.stepCount ?? 0)
                            let statusLabel = activeRun?.status == "awaiting_approval"
                                ? l10n.tr(.companionStatusAwaitingApproval, fallback: "Waiting for your approval…")
                                : (stepCount > 0
                                    ? l10n.trFmt(.companionStatusWorkingStep, fallback: "Working… Step {count}", args: [("count", String(stepCount))])
                                    : l10n.tr(.companionStatusStartingAgent, fallback: "Starting agent…"))
                            Text(statusLabel)
                                .font(.footnote.weight(.medium))
                                .foregroundStyle(.secondary)
                            if let lastAction = activeRun?.steps?.last?.actionSummary, !lastAction.isEmpty {
                                Text(lastAction)
                                    .font(.caption)
                                    .foregroundStyle(.tertiary)
                                    .lineLimit(2)
                            }
                        }
                        Spacer(minLength: 8)
                        if let runId = msg.runId {
                            Button(l10n.tr(.commonStop, fallback: "Stop"), role: .destructive) {
                                Task {
                                    await companionStore.stopRuns(
                                        sessionId: activeRun?.sessionId ?? matchingSessionId,
                                        runId: runId,
                                        all: false
                                    )
                                }
                            }
                            .buttonStyle(.bordered)
                            .controlSize(.mini)
                        }
                    }
                } else if !isUser, let summary = msg.executionSummary {
                    if let err = summary.error, !err.isEmpty {
                        Label {
                            Text(err)
                                .font(.footnote)
                                .foregroundStyle(VersyxTheme.errorRed)
                        } icon: {
                            Image(systemName: "exclamationmark.triangle.fill")
                                .font(.caption)
                                .foregroundStyle(VersyxTheme.errorRed)
                        }
                    } else if trimmedContent.isEmpty {
                        Text(
                            summary.status == "stopped"
                                ? l10n.tr(.companionStatusStoppedPeriod, fallback: "Stopped.")
                                : l10n.tr(.companionStatusFinishedPeriod, fallback: "Finished.")
                        )
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }

                    let footerParts = executionFooterParts(summary)
                    if !footerParts.isEmpty {
                        Text(footerParts.joined(separator: " · "))
                            .font(.caption2)
                            .foregroundStyle(.tertiary)
                    }
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .background(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .fill(isUser ? Color.accentColor.opacity(0.22) : VersyxTheme.groupedBackground)
            )
            .contextMenu {
                if !trimmedContent.isEmpty {
                    Button {
                        UIPasteboard.general.string = trimmedContent
                    } label: {
                        Label(l10n.common(.copy, fallback: "Copy"), systemImage: "doc.on.doc")
                    }
                    Button {
                        replyToMessage = msg
                    } label: {
                        Label(l10n.tr(.companionReply, fallback: "Reply"), systemImage: "arrowshape.turn.up.left")
                    }
                }
                Button {
                    Task {
                        if let branched = await companionStore.branchThread(threadId: currentThreadId, messageId: msg.id, title: nil) {
                            currentThreadId = branched.id
                            replyToMessage = nil
                        }
                    }
                } label: {
                    Label(l10n.tr(.companionBranchThread, fallback: "Branch Thread Here"), systemImage: "arrow.triangle.branch")
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: isUser ? .trailing : .leading)
    }

    private func markdownText(_ raw: String) -> Text {
        if let attr = try? AttributedString(
            markdown: raw,
            options: AttributedString.MarkdownParsingOptions(
                interpretedSyntax: .inlineOnlyPreservingWhitespace
            )
        ) {
            return Text(attr)
        }
        return Text(raw)
    }

    private func executionFooterParts(_ summary: CompanionExecutionSummaryDTO) -> [String] {
        var parts: [String] = []
        switch summary.status {
        case "completed": parts.append(l10n.tr(.companionStatusCompleted, fallback: "Completed"))
        case "stopped": parts.append(l10n.tr(.companionStatusStopped, fallback: "Stopped"))
        case "error": parts.append(l10n.tr(.companionStatusFailed, fallback: "Failed"))
        default: break
        }
        if let steps = summary.stepCount, steps > 0 {
            parts.append(
                l10n.trPlural(
                    .companionStepsCount,
                    count: UInt64(steps),
                    fallbackSingular: "{count} step",
                    fallbackPlural: "{count} steps"
                )
            )
        }
        if let tools = summary.toolCallCount, tools > 0 {
            parts.append(
                l10n.trPlural(
                    .companionActionsCount,
                    count: UInt64(tools),
                    fallbackSingular: "{count} action",
                    fallbackPlural: "{count} actions"
                )
            )
        }
        if let ms = summary.durationMs, ms >= 1000 {
            let secs = Int((Double(ms) / 1000.0).rounded())
            parts.append("\(secs)s")
        }
        return parts
    }

    private func sendGoal() {
        let goal = draftGoal.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !goal.isEmpty else { return }
        guard let targetSessionId = matchingSessionId else {
            sendError = l10n.tr(.companionErrNoLiveSession, fallback: "No live remote desktop session is open on your PC for this computer.")
            return
        }
        let replyId = replyToMessage?.id
        sendError = nil
        isSending = true
        Task {
            let ok = await companionStore.sendThreadMessage(
                threadId: currentThreadId,
                goal: goal,
                sessionId: targetSessionId,
                replyToMessageId: replyId
            )
            isSending = false
            if ok {
                draftGoal = ""
                replyToMessage = nil
            } else {
                sendError = companionStore.errorMessage ?? l10n.tr(.companionErrSendFailed, fallback: "Couldn't send message to your desktop.")
            }
        }
    }
}
