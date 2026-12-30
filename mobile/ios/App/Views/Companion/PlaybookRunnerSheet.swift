import SwiftUI
import VersyxDeskLogic

/// Parameterized AI Playbook runner sheet.
/// Security invariant: parameters marked `secret == true` ALWAYS render with `SecureField`,
/// are never logged or saved to disk, and are scrubbed immediately on submit, dismiss, or Vault lock.
struct PlaybookRunnerSheet: View {
    @ObservedObject var companionStore: CompanionStore
    let playbook: CompanionPlaybookDTO
    let defaultSessionId: String?

    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var paramValues: [String: String] = [:]
    @State private var isRunning: Bool = false

    var body: some View {
        NavigationStack {
            Form {
                if let desc = playbook.description, !desc.isEmpty {
                    Section {
                        Text(desc)
                            .font(VersyxTheme.ui(13))
                            .foregroundStyle(VersyxTheme.textSecondary)
                    }
                    .listRowBackground(VersyxTheme.surface)
                }

                if let params = playbook.params, !params.isEmpty {
                    Section("Parameters") {
                        ForEach(params) { param in
                            VStack(alignment: .leading, spacing: 4) {
                                HStack(spacing: 4) {
                                    Text(param.label ?? param.name)
                                        .font(VersyxTheme.ui(13, weight: .medium))
                                        .foregroundStyle(VersyxTheme.textPrimary)
                                    if param.required == true {
                                        Text("*").foregroundStyle(VersyxTheme.warningAmber)
                                    }
                                    if param.secret == true {
                                        VersyxBadge(text: "SECRET", tint: VersyxTheme.warningAmber)
                                    }
                                }
                                let binding = Binding<String>(
                                    get: { paramValues[param.name] ?? param.defaultValue ?? "" },
                                    set: { paramValues[param.name] = $0 }
                                )
                                if param.secret == true {
                                    SecureField("Enter secret value…", text: binding)
                                        .textInputAutocapitalization(.never)
                                        .autocorrectionDisabled()
                                } else {
                                    TextField(param.defaultValue ?? "Enter value…", text: binding)
                                        .textInputAutocapitalization(.never)
                                        .autocorrectionDisabled()
                                }
                            }
                            .padding(.vertical, 2)
                            .listRowBackground(VersyxTheme.surface)
                        }
                    }
                }

                Section {
                    Button {
                        executePlaybook()
                    } label: {
                        HStack {
                            Spacer()
                            if isRunning {
                                ProgressView().tint(VersyxTheme.textPrimary)
                            } else {
                                Label("Run Playbook", systemImage: "play.fill")
                                    .font(VersyxTheme.ui(14, weight: .semibold))
                            }
                            Spacer()
                        }
                    }
                    .disabled(isRunning)
                    .listRowBackground(VersyxTheme.active)
                }
            }
            .scrollContentBackground(.hidden)
            .background(VersyxTheme.stage)
            .navigationTitle(playbook.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") {
                        scrubDraftValues()
                        dismiss()
                    }
                }
            }
        }
        .preferredColorScheme(.dark)
        .onDisappear { scrubDraftValues() }
        .onChange(of: companionStore.connectionState) { _, next in
            if next.isVaultLocked {
                scrubDraftValues()
                dismiss()
            }
        }
        .onChange(of: vault.isLocked) { _, locked in
            if locked {
                scrubDraftValues()
                dismiss()
            }
        }
        .overlay {
            if vault.isLocked || vault.isAppPrivacyVeilActive {
                VersyxTheme.stage.ignoresSafeArea()
            }
        }
    }

    private func executePlaybook() {
        isRunning = true
        var payload: [String: String] = [:]
        for param in playbook.params ?? [] {
            payload[param.name] = paramValues[param.name] ?? param.defaultValue ?? ""
        }
        scrubDraftValues()
        Task {
            _ = await companionStore.runPlaybook(
                playbookId: playbook.id,
                sessionId: defaultSessionId,
                threadId: companionStore.activeThread?.id,
                params: payload
            )
            payload.removeAll()
            isRunning = false
            dismiss()
        }
    }

    private func scrubDraftValues() {
        for key in Array(paramValues.keys) {
            paramValues[key] = ""
        }
        paramValues.removeAll(keepingCapacity: false)
    }
}
