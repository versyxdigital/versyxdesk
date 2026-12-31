import SwiftUI
import VersyxDeskLogic

/// Bidirectional Support Chat sheet between the mobile operator and the local Windows Host user.
struct SupportChatSheet: View {
    @ObservedObject var viewModel: SessionViewModel
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var draftMessage: String = ""

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 10) {
                            if viewModel.supportChatMessages.isEmpty {
                                Text(l10n.trFmt(.sessionChatEmpty, fallback: "Send a message to the local operator on {host}.", args: [("host", viewModel.host.name)]))
                                    .font(VersyxTheme.ui(13))
                                    .foregroundStyle(VersyxTheme.textMuted)
                                    .frame(maxWidth: .infinity, alignment: .center)
                                    .padding(.top, 40)
                            } else {
                                ForEach(viewModel.supportChatMessages) { msg in
                                    let isSelf = msg.sender.lowercased() == "client" || msg.sender.lowercased() == "self"
                                    VStack(alignment: isSelf ? .trailing : .leading, spacing: 4) {
                                        Text(msg.senderName)
                                            .font(VersyxTheme.mono(10))
                                            .foregroundStyle(VersyxTheme.textMuted)
                                        Text(msg.text)
                                            .font(VersyxTheme.ui(13))
                                            .foregroundStyle(VersyxTheme.textPrimary)
                                            .padding(.horizontal, 12)
                                            .padding(.vertical, 8)
                                            .background(
                                                RoundedRectangle(cornerRadius: VersyxTheme.radiusSM)
                                                    .fill(isSelf ? VersyxTheme.active : VersyxTheme.surface)
                                            )
                                            .overlay(
                                                RoundedRectangle(cornerRadius: VersyxTheme.radiusSM)
                                                    .strokeBorder(VersyxTheme.hairline, lineWidth: 1)
                                            )
                                    }
                                    .frame(maxWidth: .infinity, alignment: isSelf ? .trailing : .leading)
                                    .id(msg.id)
                                }
                            }
                        }
                        .padding(14)
                    }
                    .onChange(of: viewModel.supportChatMessages.count) { _, _ in
                        if let last = viewModel.supportChatMessages.last {
                            proxy.scrollTo(last.id, anchor: .bottom)
                        }
                    }
                }

                HairlineDivider()

                HStack(spacing: 8) {
                    TextField(l10n.tr(.sessionChatPlaceholder, fallback: "Message operator…"), text: $draftMessage)
                        .font(VersyxTheme.ui(14))
                        .foregroundStyle(VersyxTheme.textPrimary)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 8)
                        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.input))
                        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).stroke(VersyxTheme.hairline, lineWidth: 1))
                        .submitLabel(.send)
                        .onSubmit(sendDraft)

                    Button(l10n.common(.send, fallback: "Send"), action: sendDraft)
                        .buttonStyle(VersyxChromeButtonStyle(variant: .primary))
                        .disabled(draftMessage.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
                .padding(12)
                .background(VersyxTheme.surface)
            }
            .background(VersyxTheme.stage)
            .versyxKeyboardDismissBar(dismissLabel: l10n.tr(.sessionShellDismissKeyboard, fallback: "Dismiss keyboard"))
            .navigationTitle(l10n.tr(.sessionSupportChat, fallback: "Support Chat"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(l10n.common(.done, fallback: "Done")) { dismiss() }
                }
            }
        }
        .preferredColorScheme(.dark)
        .onAppear { viewModel.markSupportChatRead() }
        .onChange(of: vault.isLocked) { _, locked in
            if locked { dismiss() }
        }
        .overlay {
            if vault.isLocked || vault.isAppPrivacyVeilActive {
                VersyxTheme.stage.ignoresSafeArea()
            }
        }
    }

    private func sendDraft() {
        let text = draftMessage
        draftMessage = ""
        viewModel.sendSupportChatMessage(text)
    }
}
