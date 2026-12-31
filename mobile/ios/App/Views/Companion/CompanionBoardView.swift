import SwiftUI
import VersyxDeskLogic

/// Displays live multi-agent Shared Board notes, active Input Lease holder + FIFO waiter queue,
/// claimed targets, and an operator Steer composer (`postCoopNote`).
struct CompanionBoardView: View {
    @ObservedObject var companionStore: CompanionStore
    let sessionId: String
    let hostName: String

    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var steerNote: String = ""
    @State private var isPosting: Bool = false

    private var snapshot: CompanionCoopSnapshotDTO? {
        companionStore.coopBySession[sessionId]
    }

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                List {
                    Section(l10n.tr(.companionBoardActiveControl, fallback: "Active Control")) {
                        if let active = snapshot?.lease?.active {
                            VStack(alignment: .leading, spacing: 4) {
                                HStack {
                                    Circle().fill(VersyxTheme.liveGreen).frame(width: 7, height: 7)
                                    Text(active.agentLabel ?? l10n.tr(.companionBoardActiveAgent, fallback: "Active Agent"))
                                        .font(VersyxTheme.ui(13, weight: .semibold))
                                        .foregroundStyle(VersyxTheme.textPrimary)
                                }
                                if let summary = active.actionSummary {
                                    Text(summary)
                                        .font(VersyxTheme.mono(11))
                                        .foregroundStyle(VersyxTheme.textSecondary)
                                }
                            }
                            .listRowBackground(VersyxTheme.surface)
                        } else {
                            Text(l10n.tr(.companionBoardNoActiveAgent, fallback: "No agent is currently controlling your PC."))
                                .font(VersyxTheme.ui(12))
                                .foregroundStyle(VersyxTheme.textMuted)
                                .listRowBackground(VersyxTheme.surface)
                        }

                        if let waiters = snapshot?.lease?.waiters, !waiters.isEmpty {
                            ForEach(Array(waiters.enumerated()), id: \.offset) { idx, waiter in
                                HStack {
                                    Text("#\(idx + 1)")
                                        .font(VersyxTheme.mono(10))
                                        .foregroundStyle(VersyxTheme.textDim)
                                    Text(waiter.agentLabel ?? l10n.tr(.companionBoardQueuedAgent, fallback: "Queued Agent"))
                                        .font(VersyxTheme.ui(12))
                                        .foregroundStyle(VersyxTheme.textSecondary)
                                }
                                .listRowBackground(VersyxTheme.surface)
                            }
                        }
                    }

                    if let claims = snapshot?.board?.claims, !claims.isEmpty {
                        Section(l10n.tr(.companionBoardClaimedTargets, fallback: "Claimed Regions / Targets")) {
                            ForEach(claims) { claim in
                                HStack {
                                    Text(claim.targetKey)
                                        .font(VersyxTheme.mono(12))
                                        .foregroundStyle(VersyxTheme.textPrimary)
                                    Spacer()
                                    Text(claim.agentLabel)
                                        .font(VersyxTheme.mono(11))
                                        .foregroundStyle(VersyxTheme.textMuted)
                                }
                                .listRowBackground(VersyxTheme.surface)
                            }
                        }
                    }

                    Section(l10n.tr(.companionBoardNotesHeader, fallback: "Shared Board Notes")) {
                        let notes = snapshot?.board?.notes ?? []
                        if notes.isEmpty {
                            Text(l10n.tr(.companionBoardNotesEmpty, fallback: "No notes yet. Send a message below to guide running agents."))
                                .font(VersyxTheme.ui(12))
                                .foregroundStyle(VersyxTheme.textMuted)
                                .listRowBackground(VersyxTheme.surface)
                        } else {
                            ForEach(notes) { note in
                                VStack(alignment: .leading, spacing: 4) {
                                    HStack {
                                        Text(note.authorLabel)
                                            .font(VersyxTheme.mono(10, weight: .semibold))
                                            .foregroundStyle(VersyxTheme.liveGreen)
                                        Spacer()
                                        if let kind = note.kind {
                                            VersyxBadge(text: kind.uppercased(), tint: VersyxTheme.textMuted)
                                        }
                                    }
                                    Text(note.message)
                                        .font(VersyxTheme.ui(13))
                                        .foregroundStyle(VersyxTheme.textPrimary)
                                }
                                .padding(.vertical, 2)
                                .listRowBackground(VersyxTheme.surface)
                            }
                        }
                    }
                }
                .listStyle(.insetGrouped)
                .scrollContentBackground(.hidden)
                .background(VersyxTheme.stage)

                HairlineDivider()

                HStack(spacing: 8) {
                    TextField(l10n.tr(.companionBoardSteerPlaceholder, fallback: "Send a note to guide agents…"), text: $steerNote)
                        .font(VersyxTheme.ui(13))
                        .foregroundStyle(VersyxTheme.textPrimary)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 8)
                        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.input))
                        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).stroke(VersyxTheme.hairline, lineWidth: 1))

                    Button(l10n.tr(.companionBoardSteerBtn, fallback: "Steer")) {
                        let text = steerNote
                        steerNote = ""
                        isPosting = true
                        Task {
                            _ = await companionStore.postCoopNote(sessionId: sessionId, text: text, author: "iOS Operator")
                            isPosting = false
                        }
                    }
                    .buttonStyle(VersyxChromeButtonStyle(variant: .primary))
                    .disabled(isPosting || steerNote.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
                .padding(12)
                .background(VersyxTheme.surface)
            }
            .background(VersyxTheme.stage)
            .versyxKeyboardDismissBar(dismissLabel: l10n.tr(.sessionShellDismissKeyboard, fallback: "Dismiss keyboard"))
            .navigationTitle(l10n.trFmt(.companionBoardTitle, fallback: "Board · {host}", args: [("host", hostName)]))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(l10n.common(.done, fallback: "Done")) { dismiss() }
                }
            }
        }
        .preferredColorScheme(.dark)
        .task {
            await companionStore.loadCoop(sessionId: sessionId)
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
}
