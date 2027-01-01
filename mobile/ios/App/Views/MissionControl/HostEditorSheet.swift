import SwiftUI
import UniformTypeIdentifiers
import VersyxDeskLogic

/// Native iOS Settings-style Add / Edit Windows PC form using SwiftUI's inset-grouped `Form`,
/// `Section`, `LabeledContent`, `Picker`, and `DisclosureGroup` components.
struct HostEditorSheet: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var l10n: LocalizationStore
    @ObservedObject var store: MissionControlStore
    let coreBridge: VersyxCoreBridgeProtocol
    let editingHost: SavedHostMetadata?
    let pairingDraft: ParsedHostPairing?

    @StateObject private var bonjour = BonjourDiscoveryService()

    // Non-secret fields
    @State private var name: String = ""
    @State private var hostDescription: String = ""
    @State private var selectedProtocol: RemoteProtocol = .native
    @State private var hostname: String = ""
    @State private var portText: String = "4685"
    @State private var username: String = ""
    @State private var domain: String = ""
    @State private var rdpSecurity: RdpSecurityMode = .any
    @State private var ignoreCert: Bool = false
    @State private var pinnedCertSha256: String = ""
    @State private var transportMode: NativeTransportPreference = .auto
    @State private var macAddress: String = ""
    @State private var wolBroadcast: String = ""
    @State private var enableAudio: Bool = true
    @State private var enableMobileAbr: Bool = true
    @State private var tagsText: String = ""

    // Progressive disclosure states
    @State private var showAdvancedConnection: Bool = false
    @State private var showWolSection: Bool = false
    @State private var showSshSection: Bool = false

    // Secret fields (scrubbed on dismiss; persisted strictly to Keychain)
    @State private var passwordOrToken: String = ""
    @State private var showSecretFields: Bool = false

    // SSH Jump Host
    @State private var sshEnabled: Bool = false
    @State private var sshJumpHost: String = ""
    @State private var sshJumpPortText: String = "22"
    @State private var sshUsername: String = ""
    @State private var sshAuthMethod: SshAuthKind = .privateKey
    @State private var sshPrivateKeyPem: String = ""
    @State private var sshKeyPassphrase: String = ""
    @State private var sshPassword: String = ""
    @State private var sshPinnedHostKey: String = ""
    @State private var sshUseKnownHosts: Bool = true
    @State private var isProbingSshKey: Bool = false
    @State private var showPemImporter: Bool = false

    @State private var rustDiscoveredHosts: [DiscoveredHostModel] = []
    @State private var errorMessage: String?
    @State private var infoMessage: String?
    @State private var didSeedInitialState: Bool = false
    @State private var secretsLoadFailed: Bool = false

    private var isManualNewHost: Bool {
        editingHost == nil && pairingDraft == nil
    }

    var body: some View {
        NavigationStack {
            Form {
                // Centered device identity header when pre-filled from a valid pairing link
                if let draft = pairingDraft {
                    if draft.isExpired() {
                        expiredPairingSection(draft)
                    } else {
                        pairingIdentityHeader(draft)
                    }
                }

                // Inline error or informational status (reserved for issues requiring attention)
                if let err = errorMessage {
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

                if let info = infoMessage {
                    Section {
                        Label {
                            Text(info)
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                        } icon: {
                            Image(systemName: "checkmark.circle.fill")
                                .foregroundStyle(VersyxTheme.liveGreen)
                        }
                    }
                    .listRowBackground(VersyxTheme.groupedBackground)
                }

                // Contextual Nearby computers list — shown only when adding a computer manually
                if isManualNewHost {
                    nearbyComputersSection
                }

                computerSection
                connectionSection
                credentialsSection
                optionsSection
                moreOptionsSection
            }
            .scrollContentBackground(.hidden)
            .background(VersyxTheme.stage)
            .versyxKeyboardDismissBar(dismissLabel: l10n.tr(.sessionShellDismissKeyboard, fallback: "Dismiss keyboard"))
            .navigationTitle(
                editingHost == nil
                    ? l10n.tr(.hostsAddWindowsPc, fallback: "Add Windows PC")
                    : l10n.tr(.hostsEditPc, fallback: "Edit PC")
            )
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(l10n.common(.cancel, fallback: "Cancel")) { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(l10n.common(.save, fallback: "Save")) { saveTarget() }
                        .fontWeight(.semibold)
                        .disabled(hostname.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || secretsLoadFailed)
                }
            }
        }
        .preferredColorScheme(.dark)
        .fileImporter(
            isPresented: $showPemImporter,
            allowedContentTypes: [.data, .plainText],
            allowsMultipleSelection: false
        ) { result in
            importPemKey(result)
        }
        .onAppear {
            seedInitialStateIfNeeded()
            if isManualNewHost {
                bonjour.startScanning()
                Task {
                    rustDiscoveredHosts = await coreBridge.discoverNearbyHosts(timeoutMs: 1400)
                }
            }
        }
        .overlay {
            if store.vault.isLocked || store.vault.isAppPrivacyVeilActive {
                VaultLockOverlayView(vault: store.vault, showUnlockPrompt: false)
            }
        }
        .onChange(of: store.vault.isLocked) { _, locked in
            if locked {
                scrubSecrets()
                dismiss()
            }
        }
        .onDisappear {
            bonjour.stopScanning()
            scrubSecrets()
        }
    }

    // MARK: - Device Identity Header (No box, no border, no warning tint)

    private func pairingIdentityHeader(_ draft: ParsedHostPairing) -> some View {
        let displayTitle = name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? (draft.name ?? draft.host)
            : name.trimmingCharacters(in: .whitespacesAndNewlines)

        return Section {
            VStack(spacing: 10) {
                ZStack(alignment: .bottomTrailing) {
                    Image(systemName: "desktopcomputer")
                        .font(.system(size: 46, weight: .light))
                        .foregroundStyle(.primary)
                        .padding(.trailing, 6)
                        .padding(.bottom, 4)

                    Image(systemName: "checkmark.circle.fill")
                        .font(.system(size: 20, weight: .semibold))
                        .foregroundStyle(VersyxTheme.liveGreen)
                        .background(
                            Circle()
                                .fill(VersyxTheme.stage)
                                .padding(1)
                        )
                }

                VStack(spacing: 4) {
                    Text(displayTitle)
                        .font(.title2.weight(.bold))
                        .foregroundStyle(.primary)
                        .multilineTextAlignment(.center)

                    Text(
                        editingHost != nil
                            ? l10n.tr(.editorPairingUpdating, fallback: "Updating details from pairing link")
                            : l10n.tr(.editorPairingAdded, fallback: "Details added from pairing link")
                    )
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)

                    if let role = draft.role, role.isRestricted {
                        let expirySuffix = draft.expiryBadgeText().map { " · \($0)" } ?? ""
                        Text("\(role.displayBadge)\(expirySuffix)")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    } else if let expiry = draft.expiryBadgeText() {
                        Text(expiry)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 8)
            .listRowBackground(Color.clear)
            .listRowInsets(EdgeInsets(top: 4, leading: 16, bottom: 4, trailing: 16))
        }
    }

    private func expiredPairingSection(_ draft: ParsedHostPairing) -> some View {
        Section {
            Label {
                VStack(alignment: .leading, spacing: 2) {
                    Text(l10n.tr(.editorPairingExpiredTitle, fallback: "Pairing link expired"))
                        .font(.body.weight(.medium))
                        .foregroundStyle(VersyxTheme.errorRed)
                    Text(l10n.tr(.editorPairingExpiredSubtitle, fallback: "Ask the PC owner for a new QR code before connecting."))
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
            } icon: {
                Image(systemName: "exclamationmark.circle.fill")
                    .foregroundStyle(VersyxTheme.errorRed)
            }
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    // MARK: - Contextual Nearby Computers (Manual Add Only)

    private var mergedNearbyHosts: [DiscoveredHostModel] {
        var seen = Set<String>()
        var out: [DiscoveredHostModel] = []
        for item in bonjour.discoveredHosts + rustDiscoveredHosts {
            let key = "\(item.ip):\(item.port)"
            if seen.insert(key).inserted {
                out.append(item)
            }
        }
        return out
    }

    private var nearbyComputersSection: some View {
        Section {
            if !mergedNearbyHosts.isEmpty {
                ForEach(mergedNearbyHosts) { item in
                    Button {
                        applyDiscoveredHost(item)
                    } label: {
                        HStack(spacing: 12) {
                            Image(systemName: "desktopcomputer")
                                .font(.system(size: 18, weight: .regular))
                                .foregroundStyle(.primary)
                                .frame(width: 26)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(item.name)
                                    .font(.body)
                                    .foregroundStyle(.primary)
                                Text(item.ip)
                                    .font(.subheadline)
                                    .foregroundStyle(.secondary)
                            }
                            Spacer()
                            if hostname == item.ip && portText == String(item.port) {
                                Image(systemName: "checkmark")
                                    .font(.subheadline.weight(.semibold))
                                    .foregroundStyle(VersyxTheme.liveGreen)
                            }
                        }
                        .frame(minHeight: 36)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            } else if let bonjourErr = bonjour.errorMessage {
                Label {
                    Text(bonjourErr)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                } icon: {
                    Image(systemName: "wifi.exclamationmark")
                        .foregroundStyle(VersyxTheme.warningAmber)
                }
            } else if bonjour.hasCompletedInitialSweep {
                HStack {
                    Text(l10n.tr(.editorNearbyEmpty, fallback: "No computers found on this Wi-Fi network"))
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                    Spacer()
                    Button(l10n.tr(.editorNearbyScanAgain, fallback: "Scan Again")) {
                        bonjour.startScanning()
                        Task {
                            rustDiscoveredHosts = await coreBridge.discoverNearbyHosts(timeoutMs: 1400)
                        }
                    }
                    .font(.subheadline)
                }
            } else {
                HStack(spacing: 10) {
                    ProgressView()
                    Text(l10n.tr(.editorNearbyScanning, fallback: "Looking for nearby computers…"))
                        .font(.body)
                        .foregroundStyle(.secondary)
                }
            }
        } header: {
            HStack {
                Text(l10n.tr(.editorNearbyHeader, fallback: "Nearby computers"))
                    .font(VersyxTheme.sectionHeaderFont)
                    .foregroundStyle(.secondary)
                    .textCase(nil)
                Spacer()
                if bonjour.isScanning && !mergedNearbyHosts.isEmpty {
                    ProgressView().scaleEffect(0.75)
                } else if !bonjour.isScanning && !mergedNearbyHosts.isEmpty {
                    Button(l10n.common(.refresh, fallback: "Refresh")) {
                        bonjour.startScanning()
                        Task {
                            rustDiscoveredHosts = await coreBridge.discoverNearbyHosts(timeoutMs: 1400)
                        }
                    }
                    .font(.footnote)
                    .textCase(nil)
                }
            }
        } footer: {
            if mergedNearbyHosts.isEmpty && bonjour.hasCompletedInitialSweep && bonjour.errorMessage == nil {
                Text(
                    l10n.tr(
                        .editorNearbyFooter,
                        fallback: "Automatic discovery finds Windows PCs on the same Wi-Fi network when Windows is set to a Private network and LAN Discovery is enabled. For Tailscale, Public Wi-Fi, or managed networks, scan the QR code or enter the address below."
                    )
                )
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    // MARK: - Computer Section

    private var computerSection: some View {
        Section {
            inlineFieldRow(
                l10n.tr(.editorFieldName, fallback: "Name"),
                text: $name,
                placeholder: l10n.tr(.editorPlaceholderWorkstation, fallback: "Workstation")
            )
            inlineFieldRow(
                l10n.tr(.editorFieldDescription, fallback: "Description"),
                text: $hostDescription,
                placeholder: l10n.tr(.commonOptional, fallback: "Optional")
            )
        } header: {
            sectionTitle(l10n.tr(.editorSectionComputer, fallback: "Computer"))
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    // MARK: - Connection Section

    private var connectionSection: some View {
        Section {
            inlineFieldRow(l10n.tr(.editorFieldAddress, fallback: "Address"), text: $hostname, placeholder: "192.0.2.10", autocap: false)

            Picker(l10n.tr(.editorFieldProtocol, fallback: "Protocol"), selection: $selectedProtocol) {
                ForEach(RemoteProtocol.allCases, id: \.self) { proto in
                    Text(proto.pickerLabel).tag(proto)
                }
            }
            .pickerStyle(.menu)
            .tint(.secondary)
            .frame(minHeight: 34)
            .onChange(of: selectedProtocol) { oldVal, newVal in
                if portText == String(oldVal.defaultPort) || portText.isEmpty {
                    portText = String(newVal.defaultPort)
                }
            }

            DisclosureGroup(l10n.tr(.editorAdvanced, fallback: "Advanced"), isExpanded: $showAdvancedConnection) {
                inlineFieldRow(
                    l10n.tr(.editorFieldPort, fallback: "Port"),
                    text: $portText,
                    placeholder: String(selectedProtocol.defaultPort),
                    autocap: false,
                    keyboard: .numberPad
                )

                if selectedProtocol == .native {
                    Picker(l10n.tr(.editorFieldConnectionMode, fallback: "Connection mode"), selection: $transportMode) {
                        ForEach(NativeTransportPreference.allCases, id: \.self) { pref in
                            Text(pref.pickerLabel).tag(pref)
                        }
                    }
                    .pickerStyle(.menu)
                    .tint(.secondary)
                    .frame(minHeight: 34)

                    inlineFieldRow(
                        l10n.tr(.editorFieldCertificate, fallback: "Certificate"),
                        text: $pinnedCertSha256,
                        placeholder: l10n.tr(.commonAutomatic, fallback: "Automatic"),
                        autocap: false
                    )
                } else if selectedProtocol == .rdp {
                    Picker(l10n.tr(.editorFieldSecurity, fallback: "Security"), selection: $rdpSecurity) {
                        ForEach(RdpSecurityMode.allCases, id: \.self) { sec in
                            Text(sec.label).tag(sec)
                        }
                    }
                    .pickerStyle(.menu)
                    .tint(.secondary)
                    .frame(minHeight: 34)

                    Toggle(l10n.tr(.editorAllowUntrustedCert, fallback: "Allow untrusted certificate"), isOn: $ignoreCert)
                        .frame(minHeight: 34)
                }
            }
            .tint(.secondary)
            .frame(minHeight: 34)
        } header: {
            sectionTitle(l10n.tr(.editorSectionConnection, fallback: "Connection"))
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    // MARK: - Credentials Section

    private var credentialsSection: some View {
        Section {
            if selectedProtocol == .rdp {
                inlineFieldRow(l10n.tr(.editorFieldUsername, fallback: "Username"), text: $username, placeholder: "Administrator", autocap: false)
                inlineFieldRow(
                    l10n.tr(.editorFieldDomain, fallback: "Domain"),
                    text: $domain,
                    placeholder: l10n.tr(.commonOptional, fallback: "Optional"),
                    autocap: false
                )
            }

            secretFieldRow(
                selectedProtocol == .native
                    ? l10n.tr(.editorFieldAccessToken, fallback: "Access token")
                    : l10n.common(.password, fallback: "Password"),
                text: $passwordOrToken,
                placeholder: l10n.tr(.commonRequired, fallback: "Required"),
                monospacedWhenShown: selectedProtocol == .native
            )
        } header: {
            sectionTitle(l10n.tr(.editorSectionCredentials, fallback: "Credentials"))
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    // MARK: - Options Section

    private var optionsSection: some View {
        Section {
            Toggle(l10n.tr(.editorStreamAudio, fallback: "Stream audio"), isOn: $enableAudio)
                .frame(minHeight: 34)

            if selectedProtocol == .native {
                Toggle(l10n.tr(.sessionLowBandwidthAbr, fallback: "Save mobile data"), isOn: $enableMobileAbr)
                    .frame(minHeight: 34)
            }

            inlineFieldRow(
                l10n.tr(.editorFieldTags, fallback: "Tags"),
                text: $tagsText,
                placeholder: l10n.tr(.commonOptional, fallback: "Optional"),
                autocap: false
            )
        } header: {
            sectionTitle(l10n.tr(.editorSectionOptions, fallback: "Options"))
        } footer: {
            if selectedProtocol == .native {
                Text(
                    l10n.tr(
                        .editorCellularFooter,
                        fallback: "When enabled, video bandwidth adjusts automatically on 4G/5G while using full quality on Wi-Fi."
                    )
                )
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    // MARK: - Wake-on-LAN & SSH Jump Host Disclosures

    private var moreOptionsSection: some View {
        Section {
            DisclosureGroup("Wake-on-LAN", isExpanded: $showWolSection) {
                inlineFieldRow(l10n.tr(.editorFieldMacAddress, fallback: "MAC address"), text: $macAddress, placeholder: "AA:BB:CC:DD:EE:FF", autocap: false)
                inlineFieldRow(
                    l10n.tr(.editorFieldBroadcast, fallback: "Broadcast"),
                    text: $wolBroadcast,
                    placeholder: l10n.tr(.commonAutomatic, fallback: "Automatic"),
                    autocap: false
                )
            }
            .tint(.secondary)
            .frame(minHeight: 34)

            DisclosureGroup(l10n.tr(.editorSshJumpHost, fallback: "SSH jump host"), isExpanded: $showSshSection) {
                Toggle(l10n.tr(.editorUseSshJumpHost, fallback: "Use SSH jump host"), isOn: $sshEnabled)
                    .frame(minHeight: 34)

                if sshEnabled {
                    inlineFieldRow(l10n.tr(.editorFieldJumpHost, fallback: "Jump host"), text: $sshJumpHost, placeholder: "bastion.example.com", autocap: false)
                    inlineFieldRow(l10n.tr(.editorFieldSshPort, fallback: "SSH port"), text: $sshJumpPortText, placeholder: "22", autocap: false, keyboard: .numberPad)
                    inlineFieldRow(
                        l10n.tr(.editorFieldUsername, fallback: "Username"),
                        text: $sshUsername,
                        placeholder: l10n.tr(.commonRequired, fallback: "Required"),
                        autocap: false
                    )

                    Picker(l10n.tr(.editorFieldAuth, fallback: "Authentication"), selection: $sshAuthMethod) {
                        ForEach(SshAuthKind.allCases, id: \.self) { kind in
                            Text(kind.label).tag(kind)
                        }
                    }
                    .pickerStyle(.menu)
                    .tint(.secondary)
                    .frame(minHeight: 34)

                    if sshAuthMethod == .privateKey {
                        Button {
                            showPemImporter = true
                        } label: {
                            LabeledContent(l10n.tr(.editorFieldPrivateKey, fallback: "Private key")) {
                                Text(
                                    sshPrivateKeyPem.isEmpty
                                        ? l10n.tr(.editorImportFile, fallback: "Import file…")
                                        : l10n.tr(.editorKeyLoaded, fallback: "Key loaded")
                                )
                                    .foregroundStyle(sshPrivateKeyPem.isEmpty ? Color.accentColor : VersyxTheme.liveGreen)
                            }
                        }
                        .frame(minHeight: 34)

                        inlineSecretRow(
                            l10n.tr(.editorFieldKeyPassphrase, fallback: "Key passphrase"),
                            text: $sshKeyPassphrase,
                            placeholder: l10n.tr(.commonOptional, fallback: "Optional")
                        )
                    } else {
                        inlineSecretRow(
                            l10n.tr(.editorFieldSshPassword, fallback: "SSH password"),
                            text: $sshPassword,
                            placeholder: l10n.tr(.commonRequired, fallback: "Required")
                        )
                    }

                    inlineFieldRow(
                        l10n.tr(.editorFieldServerFingerprint, fallback: "Server fingerprint"),
                        text: $sshPinnedHostKey,
                        placeholder: l10n.tr(.commonOptional, fallback: "Optional"),
                        autocap: false
                    )

                    Button {
                        Task { await probeSshHostKeyNow() }
                    } label: {
                        HStack {
                            Text(l10n.tr(.editorVerifyServerKey, fallback: "Verify server key"))
                            Spacer()
                            if isProbingSshKey {
                                ProgressView()
                            }
                        }
                    }
                    .disabled(sshJumpHost.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || isProbingSshKey)
                    .frame(minHeight: 34)

                    Toggle(l10n.tr(.editorTrustSavedSshHosts, fallback: "Trust saved SSH hosts"), isOn: $sshUseKnownHosts)
                        .frame(minHeight: 34)
                }
            }
            .tint(.secondary)
            .frame(minHeight: 34)
        } header: {
            sectionTitle(l10n.tr(.editorSectionMore, fallback: "More"))
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    // MARK: - Native Row Helpers

    private func sectionTitle(_ title: String) -> some View {
        Text(title)
            .font(VersyxTheme.sectionHeaderFont)
            .foregroundStyle(.secondary)
            .textCase(nil)
    }

    private func inlineFieldRow(
        _ label: String,
        text: Binding<String>,
        placeholder: String,
        autocap: Bool = true,
        keyboard: UIKeyboardType = .default
    ) -> some View {
        HStack(spacing: 10) {
            Text(label)
                .foregroundStyle(.primary)
                .fixedSize(horizontal: true, vertical: false)
            TextField(placeholder, text: text)
                .multilineTextAlignment(.trailing)
                .autocorrectionDisabled(!autocap)
                .textInputAutocapitalization(autocap ? .words : .never)
                .keyboardType(keyboard)
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity)
        }
        .frame(minHeight: 34)
    }

    private func inlineSecretRow(
        _ label: String,
        text: Binding<String>,
        placeholder: String
    ) -> some View {
        secretFieldRow(label, text: text, placeholder: placeholder, monospacedWhenShown: false)
    }

    private func secretFieldRow(
        _ label: String,
        text: Binding<String>,
        placeholder: String,
        monospacedWhenShown: Bool
    ) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                Text(label)
                    .foregroundStyle(.primary)

                Spacer()

                Button {
                    showSecretFields.toggle()
                } label: {
                    Image(systemName: showSecretFields ? "eye.slash" : "eye")
                        .font(.body)
                        .foregroundStyle(showSecretFields ? Color.accentColor : .secondary)
                        .frame(width: 44, height: 32, alignment: .trailing)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(
                    showSecretFields
                        ? l10n.tr(.editorHideCredential, fallback: "Hide credential")
                        : l10n.tr(.editorShowCredential, fallback: "Show credential")
                )
            }

            if showSecretFields {
                let singleLineBinding = Binding<String>(
                    get: { text.wrappedValue },
                    set: { next in
                        if next.contains("\n") || next.contains("\r") {
                            text.wrappedValue = next
                                .replacingOccurrences(of: "\r", with: "")
                                .replacingOccurrences(of: "\n", with: "")
                            Task { @MainActor in versyxDismissKeyboard() }
                        } else {
                            text.wrappedValue = next
                        }
                    }
                )
                TextField(placeholder, text: singleLineBinding, axis: .vertical)
                    .lineLimit(1...4)
                    .font(monospacedWhenShown ? VersyxTheme.mono(14) : .body)
                    .foregroundStyle(.primary)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .submitLabel(.done)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                SecureField(placeholder, text: text)
                    .font(.body)
                    .foregroundStyle(.primary)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .submitLabel(.done)
                    .onSubmit { Task { @MainActor in versyxDismissKeyboard() } }
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .padding(.vertical, 2)
    }

    // MARK: - Actions

    private func seedInitialStateIfNeeded() {
        guard !didSeedInitialState else { return }
        didSeedInitialState = true

        if let existing = editingHost {
            name = existing.name
            hostDescription = existing.description ?? ""
            selectedProtocol = existing.`protocol`
            hostname = existing.hostname
            portText = String(existing.port)
            username = existing.username ?? ""
            domain = existing.domain ?? ""
            rdpSecurity = existing.rdpSecurity
            ignoreCert = existing.ignoreCert
            pinnedCertSha256 = existing.pinnedCertSha256 ?? ""
            transportMode = existing.transportMode
            macAddress = existing.macAddress ?? ""
            wolBroadcast = existing.wolBroadcast ?? ""
            enableAudio = existing.enableAudio
            enableMobileAbr = existing.enableMobileAbr
            tagsText = existing.tags.joined(separator: ", ")

            if let ssh = existing.sshTunnel {
                sshEnabled = ssh.enabled
                showSshSection = ssh.enabled
                sshJumpHost = ssh.jumpHost
                sshJumpPortText = String(ssh.jumpPort)
                sshUsername = ssh.username
                sshAuthMethod = ssh.authMethod
                sshPinnedHostKey = ssh.pinnedHostKeySha256 ?? ""
                sshUseKnownHosts = ssh.useKnownHosts
            }
            if !(existing.macAddress ?? "").isEmpty {
                showWolSection = true
            }

            do {
                let secrets = try store.vault.loadSecrets(forHostId: existing.id)
                passwordOrToken = secrets.passwordOrToken ?? ""
                sshPassword = secrets.sshPassword ?? ""
                sshPrivateKeyPem = secrets.sshPrivateKeyPem ?? ""
                sshKeyPassphrase = secrets.sshKeyPassphrase ?? ""
                secretsLoadFailed = false
            } catch {
                secretsLoadFailed = true
                errorMessage = l10n.tr(
                    .editorErrLoadSecrets,
                    fallback: "Could not load saved credentials for this PC. Saving is disabled so your existing login details aren't overwritten."
                )
            }

            if let draft = pairingDraft {
                selectedProtocol = .native
                hostname = draft.host
                portText = String(draft.port)
                if let draftName = draft.name?.trimmingCharacters(in: .whitespacesAndNewlines), !draftName.isEmpty {
                    name = draftName
                }
                if let draftToken = draft.token, !draftToken.isEmpty {
                    passwordOrToken = draftToken
                }
                if let draftFp = draft.fingerprintSha256, !draftFp.isEmpty {
                    pinnedCertSha256 = draftFp
                }
            }
        } else if let draft = pairingDraft {
            selectedProtocol = .native
            hostname = draft.host
            portText = String(draft.port)
            name = draft.name ?? draft.host
            passwordOrToken = draft.token ?? ""
            pinnedCertSha256 = draft.fingerprintSha256 ?? ""
        }
    }

    private func applyDiscoveredHost(_ host: DiscoveredHostModel) {
        selectedProtocol = .native
        hostname = host.ip
        portText = String(host.port)
        if name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            name = host.name
        }
        transportMode = host.quicEnabled ? .auto : .tcp
    }

    private func probeSshHostKeyNow() async {
        let host = sshJumpHost.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !host.isEmpty else { return }
        let port = UInt16(sshJumpPortText.trimmingCharacters(in: .whitespacesAndNewlines)) ?? 22
        isProbingSshKey = true
        errorMessage = nil
        infoMessage = nil
        defer { isProbingSshKey = false }

        do {
            let probe = try await coreBridge.probeSshHostKey(jumpHost: host, jumpPort: port, timeoutMs: 5000)
            sshPinnedHostKey = probe.fingerprintSha256
            infoMessage = l10n.trFmt(
                .editorInfoSshVerified,
                fallback: "Verified server fingerprint for {host}.",
                args: [("host", probe.jumpHost)]
            )
        } catch {
            errorMessage = l10n.trFmt(
                .editorErrSshVerify,
                fallback: "Couldn't verify SSH server: {error}",
                args: [("error", error.localizedDescription)]
            )
        }
    }

    private func importPemKey(_ result: Result<[URL], Error>) {
        switch result {
        case .failure(let err):
            errorMessage = l10n.trFmt(
                .editorErrKeyImport,
                fallback: "Could not import private key: {error}",
                args: [("error", err.localizedDescription)]
            )
        case .success(let urls):
            guard let url = urls.first else { return }
            let accessed = url.startAccessingSecurityScopedResource()
            defer { if accessed { url.stopAccessingSecurityScopedResource() } }
            do {
                let handle = try FileHandle(forReadingFrom: url)
                defer { try? handle.close() }
                let data = try handle.read(upToCount: SavedHostSecrets.maxSshPrivateKeyBytes + 1) ?? Data()
                guard data.count <= SavedHostSecrets.maxSshPrivateKeyBytes else {
                    errorMessage = l10n.tr(.editorErrKeyTooLarge, fallback: "Private key file is too large (maximum 1 MB).")
                    return
                }
                guard let pem = String(data: data, encoding: .utf8), !pem.isEmpty else {
                    errorMessage = l10n.tr(.editorErrKeyInvalid, fallback: "Selected file isn't a valid private key.")
                    return
                }
                sshPrivateKeyPem = pem
                infoMessage = l10n.trFmt(
                    .editorInfoKeyLoaded,
                    fallback: "Loaded private key ({file}).",
                    args: [("file", url.lastPathComponent)]
                )
            } catch {
                errorMessage = l10n.trFmt(
                    .editorErrKeyRead,
                    fallback: "Failed reading private key file: {error}",
                    args: [("error", error.localizedDescription)]
                )
            }
        }
    }

    private func saveTarget() {
        errorMessage = nil
        let cleanHost = hostname.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanHost.isEmpty else {
            errorMessage = l10n.tr(.editorErrAddressRequired, fallback: "Address is required.")
            return
        }
        guard let port = UInt16(portText.trimmingCharacters(in: .whitespacesAndNewlines)), port > 0 else {
            errorMessage = l10n.tr(.editorErrPortRange, fallback: "Port must be between 1 and 65535.")
            return
        }

        let sshMeta: SshTunnelMetadata?
        if sshEnabled {
            let jh = sshJumpHost.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !jh.isEmpty else {
                errorMessage = l10n.tr(.editorErrSshHostRequired, fallback: "Enter an SSH jump host address or turn off SSH jump host.")
                return
            }
            let jp = UInt16(sshJumpPortText.trimmingCharacters(in: .whitespacesAndNewlines)) ?? 22
            sshMeta = SshTunnelMetadata(
                enabled: true,
                jumpHost: jh,
                jumpPort: jp,
                username: sshUsername.trimmingCharacters(in: .whitespacesAndNewlines),
                authMethod: sshAuthMethod,
                pinnedHostKeySha256: sshPinnedHostKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : sshPinnedHostKey.trimmingCharacters(in: .whitespacesAndNewlines),
                useKnownHosts: sshUseKnownHosts
            )
        } else {
            sshMeta = nil
        }

        let parsedTags = tagsText
            .split(separator: ",")
            .map { String($0).trimmingCharacters(in: .whitespacesAndNewlines) }

        let metadata = SavedHostMetadata(
            id: editingHost?.id ?? UUID().uuidString.lowercased(),
            name: name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? cleanHost : name.trimmingCharacters(in: .whitespacesAndNewlines),
            description: hostDescription.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : hostDescription.trimmingCharacters(in: .whitespacesAndNewlines),
            protocol: selectedProtocol,
            hostname: cleanHost,
            port: port,
            username: username.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : username.trimmingCharacters(in: .whitespacesAndNewlines),
            domain: domain.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : domain.trimmingCharacters(in: .whitespacesAndNewlines),
            rdpSecurity: rdpSecurity,
            ignoreCert: ignoreCert,
            pinnedCertSha256: pinnedCertSha256.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : pinnedCertSha256,
            transportMode: transportMode,
            macAddress: macAddress.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : macAddress,
            wolBroadcast: wolBroadcast.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : wolBroadcast.trimmingCharacters(in: .whitespacesAndNewlines),
            width: editingHost?.width,
            height: editingHost?.height,
            dpi: editingHost?.dpi,
            enableAudio: enableAudio,
            enableMobileAbr: enableMobileAbr,
            sshTunnel: sshMeta,
            tags: parsedTags,
            createdAt: editingHost?.createdAt ?? ISO8601DateFormatter().string(from: Date())
        )

        let cleanedTokenOrPassword: String
        if selectedProtocol == .native {
            cleanedTokenOrPassword = passwordOrToken.trimmingCharacters(in: .whitespacesAndNewlines)
        } else {
            cleanedTokenOrPassword = passwordOrToken
                .replacingOccurrences(of: "\r", with: "")
                .replacingOccurrences(of: "\n", with: "")
        }
        let cleanedSshPassword = sshPassword
            .replacingOccurrences(of: "\r", with: "")
            .replacingOccurrences(of: "\n", with: "")
        let cleanedSshPassphrase = sshKeyPassphrase
            .replacingOccurrences(of: "\r", with: "")
            .replacingOccurrences(of: "\n", with: "")

        let secrets = SavedHostSecrets(
            passwordOrToken: cleanedTokenOrPassword,
            sshPassword: sshEnabled && sshAuthMethod == .password ? cleanedSshPassword : nil,
            sshPrivateKeyPem: sshEnabled && sshAuthMethod == .privateKey ? sshPrivateKeyPem : nil,
            sshKeyPassphrase: sshEnabled && sshAuthMethod == .privateKey ? cleanedSshPassphrase : nil
        )

        do {
            try store.upsertHost(metadata, secrets: secrets)
            scrubSecrets()
            dismiss()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    private func scrubSecrets() {
        showSecretFields = false
        passwordOrToken = ""
        sshPassword = ""
        sshPrivateKeyPem = ""
        sshKeyPassphrase = ""
    }
}
