import SwiftUI
import UniformTypeIdentifiers
import VersyxDeskLogic

/// Security Vault & Encrypted `.vxdbackup` Import/Export Sheet.
/// Provides Face ID / Touch ID lock settings, idle timeout, manual lock, and full wire-compatible
/// Argon2id + XChaCha20-Poly1305 `.vxdbackup` export & 2-step dry-run restore via iOS Files.
struct VaultAndBackupSheet: View {
    @Environment(\.dismiss) private var dismiss
    @ObservedObject var store: MissionControlStore
    @ObservedObject var vault: VaultCoordinator

    @State private var selectedTab: Int = 0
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

    private let timeoutOptions: [(label: String, seconds: Int)] = [
        ("Immediately", 0),
        ("1 minute", 60),
        ("5 minutes", 300),
        ("15 minutes", 900)
    ]

    var body: some View {
        NavigationStack {
            ZStack {
                VersyxTheme.stage.ignoresSafeArea()

                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        segmentedTabs

                        if let err = errorBanner {
                            bannerCard(text: err, tint: VersyxTheme.errorRed, icon: "exclamationmark.triangle")
                        }
                        if let ok = statusBanner {
                            bannerCard(text: ok, tint: VersyxTheme.liveGreen, icon: "checkmark.circle")
                        }

                        if selectedTab == 0 {
                            vaultLockSection
                        } else {
                            backupSection
                        }
                    }
                    .padding(16)
                }
            }
            .navigationTitle("Security Vault")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Done") { dismiss() }
                        .foregroundStyle(VersyxTheme.textPrimary)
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
                statusBanner = "Encrypted .vxdbackup archive saved."
                errorBanner = nil
            case .failure(let err):
                errorBanner = "Export failed: \(err.localizedDescription)"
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

    private var segmentedTabs: some View {
        HStack(spacing: 4) {
            tabButton(title: "Vault Lock", index: 0)
            tabButton(title: "Backup & Restore", index: 1)
        }
        .padding(3)
        .background(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                .fill(VersyxTheme.input)
        )
        .overlay(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                .strokeBorder(VersyxTheme.hairline, lineWidth: 1)
        )
    }

    private func tabButton(title: String, index: Int) -> some View {
        Button {
            selectedTab = index
            errorBanner = nil
            statusBanner = nil
        } label: {
            Text(title)
                .font(VersyxTheme.ui(13, weight: selectedTab == index ? .semibold : .medium))
                .frame(maxWidth: .infinity)
                .padding(.vertical, 8)
                .foregroundStyle(selectedTab == index ? VersyxTheme.textPrimary : VersyxTheme.textMuted)
                .background(
                    RoundedRectangle(cornerRadius: VersyxTheme.radiusXS, style: .continuous)
                        .fill(selectedTab == index ? VersyxTheme.active : Color.clear)
                )
        }
        .buttonStyle(.plain)
    }

    // MARK: - Tab 1: Hardware Keychain & Face ID / Touch ID Lock

    private var vaultLockSection: some View {
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    Image(systemName: "key.fill")
                        .foregroundStyle(VersyxTheme.liveGreen)
                    Text("Hardware Keychain Active")
                        .font(VersyxTheme.ui(14, weight: .semibold))
                        .foregroundStyle(VersyxTheme.textPrimary)
                }
                Text("All Versyx Native tokens, RDP/VNC passwords, and SSH private keys are stored exclusively in the iOS Keychain (`WhenUnlockedThisDeviceOnly`, iCloud Keychain sync disabled).")
                    .font(VersyxTheme.ui(12, weight: .regular))
                    .foregroundStyle(VersyxTheme.textSecondary)
            }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                    .fill(VersyxTheme.card)
            )
            .overlay(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                    .strokeBorder(VersyxTheme.hairline, lineWidth: 1)
            )

            VStack(alignment: .leading, spacing: 12) {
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
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Require \(vault.availableBiometry.displayName) to Unlock")
                            .font(VersyxTheme.ui(13, weight: .medium))
                            .foregroundStyle(VersyxTheme.textPrimary)
                        Text("Covers app switcher snapshots and wipes decrypted in-memory caches on lock.")
                            .font(VersyxTheme.ui(11, weight: .regular))
                            .foregroundStyle(VersyxTheme.textMuted)
                    }
                }
                .tint(VersyxTheme.liveGreen)

                if vault.biometricLockEnabled {
                    HairlineDivider()

                    HStack {
                        Text("Auto-lock after background")
                            .font(VersyxTheme.ui(13, weight: .regular))
                            .foregroundStyle(VersyxTheme.textSecondary)
                        Spacer()
                        Picker("Idle Timeout", selection: Binding(
                            get: { vault.idleTimeoutSeconds },
                            set: { secs in
                                vault.setIdleTimeoutSeconds(secs)
                                do {
                                    try store.persistCatalog()
                                    errorBanner = nil
                                } catch {
                                    errorBanner = "Failed saving vault timeout: \(error.localizedDescription)"
                                }
                            }
                        )) {
                            ForEach(timeoutOptions, id: \.seconds) { opt in
                                Text(opt.label).tag(opt.seconds)
                            }
                        }
                        .tint(VersyxTheme.textPrimary)
                    }

                    Toggle(isOn: Binding(
                        get: { vault.disconnectOnLock },
                        set: { val in
                            vault.setDisconnectOnLock(val)
                            do {
                                try store.persistCatalog()
                                errorBanner = nil
                            } catch {
                                errorBanner = "Failed saving vault preference: \(error.localizedDescription)"
                            }
                        }
                    )) {
                        Text("Disconnect active remote session on lock")
                            .font(VersyxTheme.ui(13, weight: .regular))
                            .foregroundStyle(VersyxTheme.textSecondary)
                    }
                    .tint(VersyxTheme.liveGreen)

                    HairlineDivider()

                    Button {
                        vault.lockNow()
                        dismiss()
                    } label: {
                        Label("Lock Vault Now", systemImage: "lock.fill")
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(VersyxChromeButtonStyle(variant: .amber))
                }
            }
            .padding(14)
            .background(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                    .fill(VersyxTheme.card)
            )
            .overlay(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                    .strokeBorder(VersyxTheme.hairline, lineWidth: 1)
            )
        }
    }

    // MARK: - Tab 2: .vxdbackup Import & Export Parity

    private var backupSection: some View {
        VStack(alignment: .leading, spacing: 16) {
            // Import card
            VStack(alignment: .leading, spacing: 10) {
                VersyxSectionHeader(title: "Import .vxdbackup Archive")
                Text("Decrypts VersyxDesk Desktop or Mobile `.vxdbackup` archives (Argon2id + XChaCha20-Poly1305) in memory with dry-run preview before importing into Keychain.")
                    .font(VersyxTheme.ui(12, weight: .regular))
                    .foregroundStyle(VersyxTheme.textSecondary)

                Button {
                    showFileImporter = true
                } label: {
                    Label(pendingFileName ?? "Choose .vxdbackup File…", systemImage: "doc.badge.plus")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(VersyxChromeButtonStyle(variant: .secondary))

                if pendingRawBackupData != nil {
                    SecureField("Backup passphrase", text: $importPassphrase)
                        .textFieldStyle(.plain)
                        .font(VersyxTheme.ui(13))
                        .foregroundStyle(VersyxTheme.textPrimary)
                        .padding(10)
                        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.input))
                        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(VersyxTheme.hairline, lineWidth: 1))

                    Button {
                        Task { await runDecryptPreview() }
                    } label: {
                        HStack {
                            if isBusy { ProgressView().tint(VersyxTheme.textPrimary) }
                            Text("Decrypt & Preview")
                        }
                        .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(VersyxChromeButtonStyle(variant: .primary))
                    .disabled(importPassphrase.isEmpty || isBusy)
                }

                if let preview = importPreview {
                    VStack(alignment: .leading, spacing: 8) {
                        HairlineDivider()
                        Text("Archive v\(preview.appVersion) · \(preview.hostsCount) target(s) · \(preview.hostsWithSecrets) with secrets · \(preview.keyDeck.count) shortcuts")
                            .font(VersyxTheme.mono(11, weight: .medium))
                            .foregroundStyle(VersyxTheme.textPrimary)
                        if preview.skippedSandboxHosts > 0 {
                            Text("Skipped \(preview.skippedSandboxHosts) desktop-only Windows Sandbox entry.")
                                .font(VersyxTheme.ui(11))
                                .foregroundStyle(VersyxTheme.textMuted)
                        }

                        Picker("Import Mode", selection: $importMode) {
                            ForEach(BackupImportModeChoice.allCases, id: \.self) { m in
                                Text(m.label).tag(m)
                            }
                        }
                        .pickerStyle(.segmented)

                        Button {
                            applyImportedBackup(preview)
                        } label: {
                            Text(importMode == .replace ? "Replace Targets & Import" : "Merge Into Vault")
                                .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(VersyxChromeButtonStyle(variant: importMode == .replace ? .amber : .primary))
                    }
                }
            }
            .padding(14)
            .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).fill(VersyxTheme.card))
            .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).strokeBorder(VersyxTheme.hairline, lineWidth: 1))

            // Export card
            VStack(alignment: .leading, spacing: 10) {
                VersyxSectionHeader(title: "Export Encrypted .vxdbackup")
                Text("Creates a portable Argon2id + XChaCha20-Poly1305 backup compatible with VersyxDesk Desktop and Android.")
                    .font(VersyxTheme.ui(12, weight: .regular))
                    .foregroundStyle(VersyxTheme.textSecondary)

                Toggle(isOn: $exportIncludeSecrets) {
                    Text("Include saved tokens, passwords & SSH keys")
                        .font(VersyxTheme.ui(12, weight: .medium))
                        .foregroundStyle(VersyxTheme.textPrimary)
                }
                .tint(VersyxTheme.liveGreen)

                SecureField("Backup passphrase (min 10 chars)", text: $exportPassphrase)
                    .textFieldStyle(.plain)
                    .font(VersyxTheme.ui(13))
                    .foregroundStyle(VersyxTheme.textPrimary)
                    .padding(10)
                    .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.input))
                    .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(VersyxTheme.hairline, lineWidth: 1))

                SecureField("Confirm passphrase", text: $exportPassphraseConfirm)
                    .textFieldStyle(.plain)
                    .font(VersyxTheme.ui(13))
                    .foregroundStyle(VersyxTheme.textPrimary)
                    .padding(10)
                    .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.input))
                    .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(VersyxTheme.hairline, lineWidth: 1))

                Button {
                    Task { await runEncryptedExport() }
                } label: {
                    HStack {
                        if isBusy { ProgressView().tint(VersyxTheme.textPrimary) }
                        Text("Create & Export .vxdbackup")
                    }
                    .frame(maxWidth: .infinity)
                }
                .buttonStyle(VersyxChromeButtonStyle(variant: .primary))
                .disabled(exportPassphrase.isEmpty || exportPassphrase != exportPassphraseConfirm || isBusy)
            }
            .padding(14)
            .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).fill(VersyxTheme.card))
            .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
        }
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
            errorBanner = "Could not open file: \(err.localizedDescription)"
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
                errorBanner = "Failed reading backup file: \(error.localizedDescription)"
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
            statusBanner = "Restored \(count) target(s) safely."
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
            errorBanner = "Passphrases do not match."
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

    private func bannerCard(text: String, tint: Color, icon: String) -> some View {
        HStack(spacing: 8) {
            Image(systemName: icon)
                .foregroundStyle(tint)
            Text(text)
                .font(VersyxTheme.ui(12, weight: .medium))
                .foregroundStyle(VersyxTheme.textPrimary)
            Spacer()
        }
        .padding(10)
        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(tint.opacity(0.12)))
        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(tint.opacity(0.4), lineWidth: 1))
    }
}
