import SwiftUI
import UniformTypeIdentifiers
import VersyxDeskLogic

/// Native iOS Settings-style Security Vault (App Lock) form.
/// Focused strictly on Face ID / Touch ID locking and auto-lock settings, with plain-language
/// explanations of what locking the app does.
struct SecurityVaultSheet: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var l10n: LocalizationStore
    @ObservedObject var store: MissionControlStore
    @ObservedObject var vault: VaultCoordinator

    @State private var errorBanner: String?

    private var timeoutOptions: [(label: String, seconds: Int)] {
        [
            (l10n.tr(.vaultTimeoutImmediately, fallback: "Immediately"), 0),
            (l10n.tr(.vaultTimeout1m, fallback: "1 minute"), 60),
            (l10n.tr(.vaultTimeout5m, fallback: "5 minutes"), 300),
            (l10n.tr(.vaultTimeout15m, fallback: "15 minutes"), 900)
        ]
    }

    var body: some View {
        NavigationStack {
            Form {
                if let err = errorBanner {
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

                Section {
                    Toggle(isOn: Binding(
                        get: { vault.biometricLockEnabled },
                        set: { next in
                            Task {
                                do {
                                    try await vault.setBiometricLockEnabled(next)
                                    try store.persistCatalog()
                                    errorBanner = nil
                                } catch {
                                    errorBanner = error.localizedDescription
                                }
                            }
                        }
                    )) {
                        Text(
                            l10n.trFmt(
                                .vaultRequireBiometry,
                                fallback: "Require {biometry}",
                                args: [("biometry", vault.availableBiometry.displayName)]
                            )
                        )
                    }
                    .frame(minHeight: 34)

                    if vault.biometricLockEnabled {
                        Picker(l10n.tr(.vaultAutoLock, fallback: "Auto-lock"), selection: Binding(
                            get: { vault.idleTimeoutSeconds },
                            set: { secs in
                                vault.setIdleTimeoutSeconds(secs)
                                do {
                                    try store.persistCatalog()
                                    errorBanner = nil
                                } catch {
                                    errorBanner = l10n.trFmt(
                                        .vaultErrSaveAutolock,
                                        fallback: "Couldn't save auto-lock setting: {error}",
                                        args: [("error", error.localizedDescription)]
                                    )
                                }
                            }
                        )) {
                            ForEach(timeoutOptions, id: \.seconds) { opt in
                                Text(opt.label).tag(opt.seconds)
                            }
                        }
                        .pickerStyle(.menu)
                        .tint(.secondary)
                        .frame(minHeight: 34)

                        Toggle(l10n.tr(.vaultDisconnectOnLock, fallback: "Disconnect active session"), isOn: Binding(
                            get: { vault.disconnectOnLock },
                            set: { val in
                                vault.setDisconnectOnLock(val)
                                do {
                                    try store.persistCatalog()
                                    errorBanner = nil
                                } catch {
                                    errorBanner = l10n.trFmt(
                                        .vaultErrSaveLockPref,
                                        fallback: "Couldn't save lock preference: {error}",
                                        args: [("error", error.localizedDescription)]
                                    )
                                }
                            }
                        ))
                        .frame(minHeight: 34)
                    }
                } header: {
                    sectionTitle(l10n.tr(.vaultSectionAppLock, fallback: "App lock"))
                } footer: {
                    Text(
                        l10n.tr(
                            .vaultAppLockFooter,
                            fallback: "Your saved access tokens, passwords, and SSH keys are stored securely on this device and aren't synced to iCloud. Turning on App Lock also hides your screen in the app switcher."
                        )
                    )
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                .listRowBackground(VersyxTheme.groupedBackground)

                if vault.biometricLockEnabled {
                    Section {
                        Button {
                            vault.lockNow()
                            dismiss()
                        } label: {
                            Label(l10n.tr(.vaultLockAppNow, fallback: "Lock App Now"), systemImage: "lock.fill")
                                .foregroundStyle(VersyxTheme.warningAmber)
                        }
                        .frame(minHeight: 34)
                    } footer: {
                        Text(
                            l10n.trFmt(
                                .vaultLockAppFooter,
                                fallback: "Locks VersyxDesk right away and hides your saved computers until you unlock with {biometry}.",
                                args: [("biometry", vault.availableBiometry.displayName)]
                            )
                        )
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    .listRowBackground(VersyxTheme.groupedBackground)
                }
            }
            .scrollContentBackground(.hidden)
            .background(VersyxTheme.stage)
            .navigationTitle(l10n.tr(.hostsSecurityVault, fallback: "Security Vault"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(l10n.common(.done, fallback: "Done")) { dismiss() }
                }
            }
        }
        .preferredColorScheme(.dark)
        .overlay {
            if vault.isLocked || vault.isAppPrivacyVeilActive {
                VaultLockOverlayView(vault: vault, showUnlockPrompt: false)
            }
        }
        .onChange(of: vault.isLocked) { _, locked in
            if locked { dismiss() }
        }
    }

    private func sectionTitle(_ title: String) -> some View {
        Text(title)
            .font(VersyxTheme.sectionHeaderFont)
            .foregroundStyle(.secondary)
            .textCase(nil)
    }
}

/// Native iOS Settings-style Backup & Restore form for importing and exporting password-protected
/// `.vxdbackup` archives compatible with VersyxDesk Desktop and Android.
struct BackupAndRestoreSheet: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var l10n: LocalizationStore
    @ObservedObject var store: MissionControlStore
    @ObservedObject var vault: VaultCoordinator

    @State private var statusBanner: String?
    @State private var errorBanner: String?

    // Import state
    @State private var showFileImporter = false
    @State private var pendingRawBackupData: Data?
    @State private var pendingFileName: String?
    @State private var importPassphrase: String = ""
    @State private var importPreview: BackupImportBundle?
    @State private var importMode: BackupImportModeChoice = .merge
    @State private var isBusy = false

    // Export state
    @State private var exportIncludeSecrets = true
    @State private var exportPassphrase: String = ""
    @State private var exportPassphraseConfirm: String = ""
    @State private var showFileExporter = false
    @State private var exportDocument: VxdBackupDocument?

    private static let backupDateFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyy-MM-dd"
        return formatter
    }()

    var body: some View {
        NavigationStack {
            Form {
                if let err = errorBanner {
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

                if let ok = statusBanner {
                    Section {
                        Label {
                            Text(ok)
                                .font(.subheadline)
                                .foregroundStyle(.primary)
                        } icon: {
                            Image(systemName: "checkmark.circle.fill")
                                .foregroundStyle(VersyxTheme.liveGreen)
                        }
                    }
                    .listRowBackground(VersyxTheme.groupedBackground)
                }

                importBackupSection
                exportBackupSection
            }
            .scrollContentBackground(.hidden)
            .background(VersyxTheme.stage)
            .versyxKeyboardDismissBar(dismissLabel: l10n.tr(.sessionShellDismissKeyboard, fallback: "Dismiss keyboard"))
            .navigationTitle(l10n.tr(.hostsBackupRestore, fallback: "Backup & Restore"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(l10n.common(.done, fallback: "Done")) { dismiss() }
                }
            }
        }
        .preferredColorScheme(.dark)
        .fileImporter(
            isPresented: $showFileImporter,
            allowedContentTypes: [.vxdBackup, .json, .data],
            allowsMultipleSelection: false
        ) { result in
            handleSelectedImportFile(result)
        }
        .fileExporter(
            isPresented: $showFileExporter,
            document: exportDocument,
            contentType: .vxdBackup,
            defaultFilename: defaultBackupFilename
        ) { result in
            exportDocument = nil
            scrubPassphrases()
            switch result {
            case .success:
                statusBanner = l10n.tr(.backupSavedOk, fallback: "Backup saved.")
                errorBanner = nil
            case .failure(let err):
                errorBanner = l10n.trFmt(
                    .backupErrSave,
                    fallback: "Couldn't save backup: {error}",
                    args: [("error", err.localizedDescription)]
                )
            }
        }
        .overlay {
            if vault.isLocked || vault.isAppPrivacyVeilActive {
                VaultLockOverlayView(vault: vault, showUnlockPrompt: false)
            }
        }
        .onChange(of: vault.isLocked) { _, locked in
            if locked {
                scrubPassphrases()
                pendingRawBackupData = nil
                importPreview = nil
                exportDocument = nil
                dismiss()
            }
        }
        .onDisappear {
            scrubPassphrases()
            pendingRawBackupData = nil
            importPreview = nil
            exportDocument = nil
        }
    }

    // MARK: - Import Backup

    private var importBackupSection: some View {
        Section {
            Button {
                showFileImporter = true
            } label: {
                LabeledContent(l10n.tr(.backupFieldFile, fallback: "Backup file")) {
                    Text(pendingFileName ?? l10n.tr(.backupChooseFile, fallback: "Choose File…"))
                        .foregroundStyle(pendingFileName == nil ? Color.accentColor : .secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
            }
            .frame(minHeight: 34)

            if pendingRawBackupData != nil {
                HStack(spacing: 10) {
                    Text(l10n.common(.password, fallback: "Password"))
                        .foregroundStyle(.primary)
                        .fixedSize(horizontal: true, vertical: false)
                    SecureField(l10n.tr(.commonRequired, fallback: "Required"), text: $importPassphrase)
                        .multilineTextAlignment(.trailing)
                        .foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity)
                }
                .frame(minHeight: 34)

                Button {
                    Task { await runDecryptPreview() }
                } label: {
                    HStack {
                        Text(l10n.tr(.backupReviewBackup, fallback: "Review Backup"))
                        Spacer()
                        if isBusy { ProgressView() }
                    }
                }
                .disabled(importPassphrase.isEmpty || isBusy)
                .frame(minHeight: 34)
            }

            if let preview = importPreview {
                LabeledContent(l10n.tr(.hostsSectionComputers, fallback: "Computers"), value: "\(preview.hostsCount)")
                    .frame(minHeight: 34)
                LabeledContent(l10n.tr(.backupSavedCredentials, fallback: "Saved credentials"), value: "\(preview.hostsWithSecrets)")
                    .frame(minHeight: 34)
                if !preview.keyDeck.isEmpty {
                    LabeledContent(l10n.tr(.inputModeShortcuts, fallback: "Shortcuts"), value: "\(preview.keyDeck.count)")
                        .frame(minHeight: 34)
                }
                if preview.skippedSandboxHosts > 0 {
                    Text(
                        l10n.trPlural(
                            .backupSkippedSandbox,
                            count: UInt64(preview.skippedSandboxHosts),
                            fallbackSingular: "Skipped {count} Windows-only sandbox entry.",
                            fallbackPlural: "Skipped {count} Windows-only sandbox entries."
                        )
                    )
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }

                Picker(l10n.tr(.backupImportMode, fallback: "Import mode"), selection: $importMode) {
                    ForEach(BackupImportModeChoice.allCases, id: \.self) { m in
                        Text(m.label).tag(m)
                    }
                }
                .pickerStyle(.menu)
                .tint(.secondary)
                .frame(minHeight: 34)

                Button(role: importMode == .replace ? .destructive : nil) {
                    applyImportedBackup(preview)
                } label: {
                    Text(
                        importMode == .replace
                            ? l10n.tr(.backupBtnReplace, fallback: "Replace & Import")
                            : l10n.tr(.backupBtnMerge, fallback: "Merge Backup")
                    )
                        .fontWeight(.semibold)
                }
                .frame(minHeight: 34)
            }
        } header: {
            sectionTitle(l10n.tr(.backupSectionImport, fallback: "Import backup"))
        } footer: {
            Text(
                l10n.tr(
                    .backupImportFooter,
                    fallback: "Restore your connections and settings from a VersyxDesk backup. You’ll be able to review everything before importing."
                )
            )
                .font(.footnote)
                .foregroundStyle(.secondary)
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    // MARK: - Export Backup

    private var exportBackupSection: some View {
        Section {
            Toggle(l10n.tr(.backupIncludeSecrets, fallback: "Include saved passwords and keys"), isOn: $exportIncludeSecrets)
                .frame(minHeight: 34)

            HStack(spacing: 10) {
                Text(l10n.common(.password, fallback: "Password"))
                    .foregroundStyle(.primary)
                    .fixedSize(horizontal: true, vertical: false)
                SecureField(l10n.tr(.backupMinChars, fallback: "Min 10 characters"), text: $exportPassphrase)
                    .multilineTextAlignment(.trailing)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity)
            }
            .frame(minHeight: 34)

            HStack(spacing: 10) {
                Text(l10n.tr(.backupConfirmPassword, fallback: "Confirm"))
                    .foregroundStyle(.primary)
                    .fixedSize(horizontal: true, vertical: false)
                SecureField(l10n.tr(.backupReenterPassword, fallback: "Re-enter password"), text: $exportPassphraseConfirm)
                    .multilineTextAlignment(.trailing)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity)
            }
            .frame(minHeight: 34)

            Button {
                Task { await runEncryptedExport() }
            } label: {
                HStack {
                    Text(l10n.tr(.backupCreateBackup, fallback: "Create Backup"))
                        .fontWeight(.semibold)
                    Spacer()
                    if isBusy { ProgressView() }
                }
            }
            .disabled(exportPassphrase.isEmpty || exportPassphrase != exportPassphraseConfirm || isBusy)
            .frame(minHeight: 34)
        } header: {
            sectionTitle(l10n.tr(.backupSectionExport, fallback: "Export backup"))
        } footer: {
            Text(
                l10n.tr(
                    .backupExportFooter,
                    fallback: "Create a secure, password-protected backup that you can restore on another device."
                )
            )
                .font(.footnote)
                .foregroundStyle(.secondary)
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    private func sectionTitle(_ title: String) -> some View {
        Text(title)
            .font(VersyxTheme.sectionHeaderFont)
            .foregroundStyle(.secondary)
            .textCase(nil)
    }

    private var defaultBackupFilename: String {
        "versyxdesk-\(Self.backupDateFormatter.string(from: Date())).vxdbackup"
    }

    private func handleSelectedImportFile(_ result: Result<[URL], Error>) {
        errorBanner = nil
        statusBanner = nil
        importPreview = nil
        switch result {
        case .failure(let err):
            errorBanner = l10n.trFmt(.backupErrOpen, fallback: "Could not open file: {error}", args: [("error", err.localizedDescription)])
        case .success(let urls):
            guard let url = urls.first else { return }
            let accessed = url.startAccessingSecurityScopedResource()
            defer { if accessed { url.stopAccessingSecurityScopedResource() } }
            do {
                let attrs = try FileManager.default.attributesOfItem(atPath: url.path)
                if let size = attrs[.size] as? NSNumber, size.intValue > VaultCoordinator.maxBackupFileBytes {
                    errorBanner = VaultError.backupTooLarge(maxBytes: VaultCoordinator.maxBackupFileBytes).localizedDescription
                    return
                }
                pendingRawBackupData = try Data(contentsOf: url)
                pendingFileName = url.lastPathComponent
            } catch {
                errorBanner = l10n.trFmt(.backupErrRead, fallback: "Failed reading backup file: {error}", args: [("error", error.localizedDescription)])
            }
        }
    }

    private func runDecryptPreview() async {
        guard let raw = pendingRawBackupData else { return }
        isBusy = true
        errorBanner = nil
        defer { isBusy = false }
        do {
            importPreview = try await vault.previewBackupArchive(rawBytes: raw, passphrase: importPassphrase)
            importPassphrase = ""
        } catch {
            errorBanner = error.localizedDescription
        }
    }

    private func applyImportedBackup(_ bundle: BackupImportBundle) {
        do {
            let count = try store.applyBackupImport(bundle, mode: importMode)
            statusBanner = l10n.trPlural(
                .backupRestoredCount,
                count: UInt64(max(0, count)),
                fallbackSingular: "Restored {count} PC from backup.",
                fallbackPlural: "Restored {count} PCs from backup."
            )
            errorBanner = nil
            importPreview = nil
            pendingRawBackupData = nil
            pendingFileName = nil
            scrubPassphrases()
        } catch {
            errorBanner = error.localizedDescription
        }
    }

    private func runEncryptedExport() async {
        guard exportPassphrase == exportPassphraseConfirm else {
            errorBanner = l10n.tr(.backupErrMismatch, fallback: "Passwords do not match.")
            return
        }
        isBusy = true
        errorBanner = nil
        defer { isBusy = false }
        do {
            let encrypted = try await vault.exportEncryptedBackup(
                hosts: store.hosts,
                keyDeck: store.customKeyDeck,
                uiLanguage: store.uiLanguageBcp47,
                includeHostSecrets: exportIncludeSecrets,
                passphrase: exportPassphrase
            )
            exportDocument = VxdBackupDocument(data: encrypted)
            showFileExporter = true
        } catch {
            errorBanner = error.localizedDescription
        }
    }

    private func scrubPassphrases() {
        importPassphrase = ""
        exportPassphrase = ""
        exportPassphraseConfirm = ""
    }
}
