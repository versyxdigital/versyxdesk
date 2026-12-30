import SwiftUI
import VersyxDeskLogic

/// Per-host AI Co-Pilot conversation thread view supporting message history, quote-reply,
/// branching from any message, and dispatching follow-up agent runs.
struct CompanionThreadView: View {
    @ObservedObject var companionStore: CompanionStore
    let threadId: String
    let activeSessionId: String?

    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var draftGoal: String = ""
    @State private var replyToMessage: CompanionMessageDTO?
    @State private var isSending: Bool = false

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                if let detail = companionStore.activeThread, detail.id == threadId {
                    ScrollViewReader { proxy in
                        ScrollView {
                            LazyVStack(alignment: .leading, spacing: 10) {
                                ForEach(detail.messages) { msg in
                                    messageBubble(msg)
                                        .id(msg.id)
                                }
                            }
                            .padding(14)
                        }
                        .onChange(of: detail.messages.count) { _, _ in
                            if let last = detail.messages.last {
                                proxy.scrollTo(last.id, anchor: .bottom)
                            }
                        }
                    }
                } else {
                    Spacer()
                    ProgressView().tint(VersyxTheme.textPrimary)
                    Spacer()
                }

                HairlineDivider()

                if let reply = replyToMessage {
                    HStack(spacing: 8) {
                        Image(systemName: "arrowshape.turn.up.left")
                            .font(.system(size: 11))
                            .foregroundStyle(VersyxTheme.liveGreen)
                        Text("Replying to: \(reply.content.prefix(64))")
                            .font(VersyxTheme.mono(11))
                            .foregroundStyle(VersyxTheme.textSecondary)
                            .lineLimit(1)
                        Spacer()
                        Button {
                            replyToMessage = nil
                        } label: {
                            Image(systemName: "xmark")
                                .font(.system(size: 11))
                                .foregroundStyle(VersyxTheme.textMuted)
                        }
                        .buttonStyle(.plain)
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .background(VersyxTheme.elevated)
                }

                HStack(spacing: 8) {
                    TextField("Instruct AI Co-Pilot…", text: $draftGoal, axis: .vertical)
                        .lineLimit(1...4)
                        .font(VersyxTheme.ui(14))
                        .foregroundStyle(VersyxTheme.textPrimary)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 8)
                        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.input))
                        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).stroke(VersyxTheme.hairline, lineWidth: 1))

                    Button {
                        sendGoal()
                    } label: {
                        if isSending {
                            ProgressView().tint(VersyxTheme.textPrimary)
                        } else {
                            Image(systemName: "arrow.up")
                                .font(.system(size: 13, weight: .semibold))
                        }
                    }
                    .buttonStyle(VersyxChromeButtonStyle(variant: .primary))
                    .disabled(isSending || draftGoal.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
                .padding(12)
                .background(VersyxTheme.surface)
            }
            .background(VersyxTheme.stage)
            .navigationTitle(companionStore.activeThread?.title ?? "Thread")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
        }
        .preferredColorScheme(.dark)
        .task {
            await companionStore.loadThread(threadId: threadId)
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

    private func messageBubble(_ msg: CompanionMessageDTO) -> some View {
        let isUser = msg.role.lowercased() == "user"
        return VStack(alignment: isUser ? .trailing : .leading, spacing: 4) {
            HStack(spacing: 6) {
                Text(msg.agentLabel ?? (isUser ? "You" : "Co-Pilot"))
                    .font(VersyxTheme.mono(10, weight: .semibold))
                    .foregroundStyle(isUser ? VersyxTheme.textSecondary : VersyxTheme.liveGreen)
                if let model = msg.model, !model.isEmpty {
                    Text(model)
                        .font(VersyxTheme.mono(9))
                        .foregroundStyle(VersyxTheme.textDim)
                }
            }

            if let quote = msg.replyQuotePreview, !quote.isEmpty {
                Text("↳ \(quote)")
                    .font(VersyxTheme.mono(10))
                    .foregroundStyle(VersyxTheme.textMuted)
                    .lineLimit(1)
            }

            Text(msg.content)
                .font(VersyxTheme.ui(13))
                .foregroundStyle(VersyxTheme.textPrimary)
                .padding(.horizontal, 12)
                .padding(.vertical, 9)
                .background(
                    RoundedRectangle(cornerRadius: VersyxTheme.radiusSM)
                        .fill(isUser ? VersyxTheme.active : VersyxTheme.surface)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: VersyxTheme.radiusSM)
                        .strokeBorder(VersyxTheme.hairline, lineWidth: 1)
                )
                .contextMenu {
                    Button {
                        replyToMessage = msg
                    } label: {
                        Label("Reply", systemImage: "arrowshape.turn.up.left")
                    }
                    Button {
                        Task {
                            _ = await companionStore.branchThread(threadId: threadId, messageId: msg.id, title: nil)
                        }
                    } label: {
                        Label("Branch Thread Here", systemImage: "arrow.triangle.branch")
                    }
                }
        }
        .frame(maxWidth: .infinity, alignment: isUser ? .trailing : .leading)
    }

    private func sendGoal() {
        let goal = draftGoal.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !goal.isEmpty else { return }
        let replyId = replyToMessage?.id
        draftGoal = ""
        replyToMessage = nil
        isSending = true
        Task {
            _ = await companionStore.sendThreadMessage(
                threadId: threadId,
                goal: goal,
                sessionId: activeSessionId,
                replyToMessageId: replyId
            )
            isSending = false
        }
    }
}
