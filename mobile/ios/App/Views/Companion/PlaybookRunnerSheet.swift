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
    @EnvironmentObject private var l10n: LocalizationStore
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
                            sectionTitle(l10n.tr(.companionPlaybookAbout, fallback: "About this playbook"))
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
                                            Text(l10n.tr(.companionPlaybookSecret, fallback: "Secret"))
                                                .font(.caption.weight(.medium))
                                                .foregroundStyle(VersyxTheme.warningAmber)
                                        }
                                    }

                                    let binding = Binding<String>(
                                        get: { paramValues[param.name] ?? param.defaultValue ?? "" },
                                        set: { paramValues[param.name] = $0 }
                                    )
                                    if param.secret == true {
                                        SecureField(l10n.tr(.commonRequired, fallback: "Required"), text: binding)
                                            .textInputAutocapitalization(.never)
                                            .autocorrectionDisabled()
                                            .foregroundStyle(.secondary)
                                    } else {
                                        TextField(param.defaultValue ?? l10n.tr(.companionPlaybookEnterValue, fallback: "Enter value…"), text: binding)
                                            .textInputAutocapitalization(.never)
                                            .autocorrectionDisabled()
                                            .foregroundStyle(.secondary)
                                    }
                                }
                                .padding(.vertical, 2)
                            }
                        } header: {
                            sectionTitle(l10n.tr(.companionPlaybookDetails, fallback: "Details"))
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
                                    Label(l10n.tr(.companionPlaybookRun, fallback: "Run Playbook"), systemImage: "play.fill")
                                        .font(.body.weight(.semibold))
                                }
                                Spacer()
                            }
                        }
                        .disabled(isRunning || defaultSessionId == nil)
                        .frame(minHeight: 36)
                    } footer: {
                        if defaultSessionId == nil {
                            Text(l10n.tr(.companionPlaybookNoSession, fallback: "Open a remote desktop session in VersyxDesk on your PC before running a Playbook."))
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                        }
                    }
                    .listRowBackground(VersyxTheme.groupedBackground)
                }
            }
            .scrollContentBackground(.hidden)
            .background(VersyxTheme.stage)
            .versyxKeyboardDismissBar(dismissLabel: l10n.tr(.sessionShellDismissKeyboard, fallback: "Dismiss keyboard"))
            .navigationTitle(playbook.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(sequenceResult == nil ? l10n.common(.cancel, fallback: "Cancel") : l10n.common(.done, fallback: "Done")) {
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
                        Text(l10n.tr(.companionPlaybookPausedSubmit, fallback: "Paused before submit"))
                            .font(.body.weight(.semibold))
                            .foregroundStyle(.primary)
                    } else if result.ok {
                        Text(l10n.tr(.companionPlaybookCompleted, fallback: "Playbook completed"))
                            .font(.body.weight(.semibold))
                            .foregroundStyle(.primary)
                    } else {
                        Text(l10n.tr(.companionPlaybookIssues, fallback: "Playbook finished with issues"))
                            .font(.body.weight(.semibold))
                            .foregroundStyle(.primary)
                    }

                    if let done = result.completedSteps, let total = result.totalSteps {
                        Text(
                            l10n.trPlural(
                                .companionPlaybookStepsProgress,
                                count: UInt64(max(0, total)),
                                fallbackSingular: "Completed {done} of {count} step on your PC.",
                                fallbackPlural: "Completed {done} of {count} steps on your PC.",
                                extraArgs: [("done", String(done))]
                            )
                        )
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

            Button(l10n.common(.done, fallback: "Done")) {
                scrubDraftValues()
                dismiss()
            }
            .fontWeight(.semibold)
            .frame(minHeight: 34)
        } header: {
            sectionTitle(l10n.tr(.companionPlaybookResult, fallback: "Result"))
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
                runError = companionStore.errorMessage ?? l10n.tr(.companionPlaybookRunFailed, fallback: "Couldn't run this Playbook.")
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
