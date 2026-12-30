import SwiftUI
import VersyxDeskLogic

/// Native iOS inset-grouped Playbook runner sheet.
/// - Prompt Playbooks: opens the newly created (or linked) conversation thread immediately so users
///   can watch live AI progress and read the final report.
/// - Action Sequence Playbooks: shows a clear completion summary before dismissing.
/// Security invariant: parameters marked `secret == true` ALWAYS render with `SecureField`,
/// are never logged or saved to disk, and are scrubbed immediately on submit, dismiss, or Vault lock.
struct PlaybookRunnerSheet: View {
    @ObservedObject var companionStore: CompanionStore
    let playbook: CompanionPlaybookDTO
    let defaultSessionId: String?
    let onOpenThread: (String) -> Void

    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var paramValues: [String: String] = [:]
    @State private var isRunning: Bool = false
    @State private var runError: String?
    @State private var sequenceResult: CompanionPlaybookRunResult?

    var body: some View {
        NavigationStack {
            Form {
                if let err = runError {
                    Section {
                        Label {
                            Text(err)
                                .font(.subheadline)
                                .foregroundStyle(.primary)
                        } icon: {
                            Image(systemName: "exclamationmark.triangle.fill")
                                .foregroundStyle(VersyxTheme.errorRed)
                        }
                    }
                    .listRowBackground(VersyxTheme.groupedBackground)
                }

                if let result = sequenceResult {
                    sequenceResultSection(result)
                } else {
                    if let desc = playbook.description, !desc.isEmpty {
                        Section {
                            Text(desc)
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                        } header: {
                            sectionTitle("About this playbook")
                        }
                        .listRowBackground(VersyxTheme.groupedBackground)
                    }

                    if let params = playbook.params, !params.isEmpty {
                        Section {
                            ForEach(params) { param in
                                VStack(alignment: .leading, spacing: 6) {
                                    HStack(spacing: 6) {
                                        Text(param.label ?? param.name)
                                            .font(.body)
                                            .foregroundStyle(.primary)
                                        if param.required == true {
                                            Text("*")
                                                .foregroundStyle(VersyxTheme.warningAmber)
                                        }
                                        Spacer()
                                        if param.secret == true {
                                            Text("Secret")
                                                .font(.caption.weight(.medium))
                                                .foregroundStyle(VersyxTheme.warningAmber)
                                        }
                                    }

                                    let binding = Binding<String>(
                                        get: { paramValues[param.name] ?? param.defaultValue ?? "" },
                                        set: { paramValues[param.name] = $0 }
                                    )
                                    if param.secret == true {
                                        SecureField("Required", text: binding)
                                            .textInputAutocapitalization(.never)
                                            .autocorrectionDisabled()
                                            .foregroundStyle(.secondary)
                                    } else {
                                        TextField(param.defaultValue ?? "Enter value…", text: binding)
                                            .textInputAutocapitalization(.never)
                                            .autocorrectionDisabled()
                                            .foregroundStyle(.secondary)
                                    }
                                }
                                .padding(.vertical, 2)
                            }
                        } header: {
                            sectionTitle("Details")
                        }
                        .listRowBackground(VersyxTheme.groupedBackground)
                    }

                    Section {
                        Button {
                            executePlaybook()
                        } label: {
                            HStack {
                                Spacer()
                                if isRunning {
                                    ProgressView()
                                } else {
                                    Label("Run Playbook", systemImage: "play.fill")
                                        .font(.body.weight(.semibold))
                                }
                                Spacer()
                            }
                        }
                        .disabled(isRunning || defaultSessionId == nil)
                        .frame(minHeight: 36)
                    } footer: {
                        if defaultSessionId == nil {
                            Text("Open a remote desktop session in VersyxDesk on your PC before running a Playbook.")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                        }
                    }
                    .listRowBackground(VersyxTheme.groupedBackground)
                }
            }
            .scrollContentBackground(.hidden)
            .background(VersyxTheme.stage)
            .navigationTitle(playbook.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(sequenceResult == nil ? "Cancel" : "Done") {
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

    private func sequenceResultSection(_ result: CompanionPlaybookRunResult) -> some View {
        Section {
            HStack(spacing: 12) {
                Image(systemName: result.ok ? "checkmark.circle.fill" : "exclamationmark.triangle.fill")
                    .font(.title2)
                    .foregroundStyle(result.ok ? VersyxTheme.liveGreen : VersyxTheme.warningAmber)

                VStack(alignment: .leading, spacing: 3) {
                    if result.pausedBeforeSubmit == true {
                        Text("Paused before submit")
                            .font(.body.weight(.semibold))
                            .foregroundStyle(.primary)
                    } else if result.ok {
                        Text("Playbook completed")
                            .font(.body.weight(.semibold))
                            .foregroundStyle(.primary)
                    } else {
                        Text("Playbook finished with issues")
                            .font(.body.weight(.semibold))
                            .foregroundStyle(.primary)
                    }

                    if let done = result.completedSteps, let total = result.totalSteps {
                        Text("Completed \(done) of \(total) \(total == 1 ? "step" : "steps") on your PC.")
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                    } else if let status = result.status, !status.isEmpty {
                        Text(status)
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .padding(.vertical, 4)

            Button("Done") {
                scrubDraftValues()
                dismiss()
            }
            .fontWeight(.semibold)
            .frame(minHeight: 34)
        } header: {
            sectionTitle("Result")
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    private func sectionTitle(_ title: String) -> some View {
        Text(title)
            .font(VersyxTheme.sectionHeaderFont)
            .foregroundStyle(.secondary)
            .textCase(nil)
    }

    private func executePlaybook() {
        runError = nil
        isRunning = true
        var payload: [String: String] = [:]
        for param in playbook.params ?? [] {
            payload[param.name] = paramValues[param.name] ?? param.defaultValue ?? ""
        }
        scrubDraftValues()
        Task {
            let result = await companionStore.runPlaybook(
                playbookId: playbook.id,
                sessionId: defaultSessionId,
                threadId: nil,
                params: payload
            )
            for key in Array(payload.keys) {
                payload[key] = ""
            }
            payload.removeAll()
            isRunning = false

            guard let result else {
                runError = companionStore.errorMessage ?? "Couldn't run this Playbook."
                return
            }

            if let threadId = result.resolvedThreadId {
                dismiss()
                onOpenThread(threadId)
            } else if result.kind == "action_sequence" {
                sequenceResult = result
            } else {
                // Secret-parameter Prompt playbook intentionally skips thread persistence;
                // dismiss back to Co-Pilot where Live / Recent runs show its progress and summary.
                dismiss()
            }
        }
    }

    private func scrubDraftValues() {
        for key in Array(paramValues.keys) {
            paramValues[key] = ""
        }
        paramValues.removeAll(keepingCapacity: false)
    }
}
