import SwiftUI
import UniformTypeIdentifiers
import VersyxDeskLogic

/// Add / Edit Windows Target sheet supporting Versyx Native v2, Direct RDP, Direct VNC,
/// SSH Jump Host (in-memory Keychain PEM or password + async Probe & Pin), native Bonjour
/// `_versyxdesk._tcp` discovery, Tailscale `100.x.y.z` presets, Wake-on-LAN, and `versyxdesk://pair` prefill.
struct HostEditorSheet: View {
    @Environment(\.dismiss) private var dismiss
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

    // Secret fields (scrubbed on dismiss; persisted strictly to Keychain)
    @State private var passwordOrToken: String = ""
    @State private var showSecretFields: Bool = false

    // SSH Jump Host / Bastion
    @State private var sshExpanded: Bool = false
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

    var body: some View {
        NavigationStack {
            ZStack {
                VersyxTheme.stage.ignoresSafeArea()

                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        if let draft = pairingDraft {
                            pairingMetadataBanner(draft)
                        }
                        if let err = errorMessage {
                            statusBanner(err, tint: VersyxTheme.errorRed, icon: "exclamationmark.triangle")
                        }
                        if let info = infoMessage {
                            statusBanner(info, tint: VersyxTheme.liveGreen, icon: "checkmark.circle")
                        }

                        if editingHost == nil {
                            nearbyDiscoverySection
                        }

                        protocolAndEndpointSection
                        credentialsSection
                        wakeOnLanSection
                        sshBastionSection
                        optionsAndTagsSection
                    }
                    .padding(16)
                }
            }
            .navigationTitle(editingHost == nil ? "Add Windows PC" : "Edit PC")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button("Cancel") { dismiss() }
                        .foregroundStyle(VersyxTheme.textSecondary)
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Save") { saveTarget() }
                        .fontWeight(.semibold)
                        .foregroundStyle(VersyxTheme.textPrimary)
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
            if editingHost == nil {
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

    // MARK: - Pairing Draft Banner (Advisory Role & Expiry Warning)

    private func pairingMetadataBanner(_ draft: ParsedHostPairing) -> some View {
        let expired = draft.isExpired()
        let tint: Color = expired ? VersyxTheme.errorRed : VersyxTheme.warningAmber

        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Image(systemName: expired ? "exclamationmark.octagon.fill" : "qrcode")
                    .foregroundStyle(expired ? VersyxTheme.errorRed : VersyxTheme.liveGreen)
                Text(
                    expired
                        ? "Pairing Link Expired"
                        : (editingHost != nil ? "Updating Existing PC from QR" : "Ready from Pairing Link")
                )
                    .font(VersyxTheme.ui(13, weight: .semibold))
                    .foregroundStyle(expired ? VersyxTheme.errorRed : VersyxTheme.textPrimary)
                Spacer()
                if let role = draft.role {
                    VersyxBadge(
                        text: role.displayBadge.uppercased(),
                        tint: role.isRestricted ? VersyxTheme.warningAmber : VersyxTheme.liveGreen,
                        fill: VersyxTheme.surface,
                        border: VersyxTheme.hairlineStrong
                    )
                }
            }

            if let badge = draft.expiryBadgeText() {
                Text(expired ? "This guest link has expired. Ask the PC owner for a new QR code." : "Guest access: \(badge).")
                    .font(VersyxTheme.ui(11, weight: .regular))
                    .foregroundStyle(expired ? VersyxTheme.errorRed : VersyxTheme.textSecondary)
            }
            if draft.fingerprintSha256 != nil {
                Text("Verified connection fingerprint included.")
                    .font(VersyxTheme.mono(10))
                    .foregroundStyle(VersyxTheme.liveGreen)
            }
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).fill(tint.opacity(expired ? 0.14 : 0.08)))
        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).strokeBorder(tint.opacity(0.45), lineWidth: 1))
    }

    // MARK: - Nearby Bonjour LAN & Tailscale Presets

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

    private var nearbyDiscoverySection: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                VersyxSectionHeader(title: "Nearby on Wi-Fi & Tailscale")
                if bonjour.isScanning {
                    ProgressView().scaleEffect(0.7).tint(VersyxTheme.textMuted)
                } else {
                    Button {
                        bonjour.startScanning()
                        Task {
                            rustDiscoveredHosts = await coreBridge.discoverNearbyHosts(timeoutMs: 1400)
                        }
                    } label: {
                        Label("Rescan", systemImage: "arrow.clockwise")
                            .font(VersyxTheme.mono(10, weight: .medium))
                            .foregroundStyle(VersyxTheme.textSecondary)
                    }
                    .buttonStyle(.plain)
                }
            }

            if !mergedNearbyHosts.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(mergedNearbyHosts) { item in
                            Button {
                                applyDiscoveredHost(item)
                            } label: {
                                VStack(alignment: .leading, spacing: 3) {
                                    HStack(spacing: 5) {
                                        Circle().fill(VersyxTheme.liveGreen).frame(width: 6, height: 6)
                                        Text(item.name)
                                            .font(VersyxTheme.ui(12, weight: .semibold))
                                            .foregroundStyle(VersyxTheme.textPrimary)
                                    }
                                    Text("\(item.ip):\(item.port)")
                                        .font(VersyxTheme.mono(10))
                                        .foregroundStyle(VersyxTheme.textMuted)
                                }
                                .padding(.horizontal, 10)
                                .padding(.vertical, 8)
                                .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.card))
                                .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            } else if let bonjourErr = bonjour.errorMessage {
                Text(bonjourErr)
                    .font(VersyxTheme.ui(11))
                    .foregroundStyle(VersyxTheme.warningAmber)
            } else if bonjour.hasCompletedInitialSweep {
                Text("No nearby PCs found. Make sure your device and PC are on the same Wi-Fi, Local Network access is enabled in Settings, and LAN Discovery is on in VersyxDesk Host — or enter a Tailscale address below.")
                    .font(VersyxTheme.ui(11))
                    .foregroundStyle(VersyxTheme.textDim)
            } else {
                Text("Looking for nearby PCs on your Wi-Fi network…")
                    .font(VersyxTheme.mono(11))
                    .foregroundStyle(VersyxTheme.textDim)
            }

            // Tailscale CGNAT & MagicDNS quick presets
            HStack(spacing: 8) {
                ForEach(TailscaleClassifier.defaultPresets) { preset in
                    Button {
                        if preset.addressHint.hasPrefix("100.") {
                            hostname = preset.addressHint
                        } else if !hostname.hasSuffix(preset.addressHint) {
                            hostname = hostname.isEmpty ? "my-pc\(preset.addressHint)" : "\(hostname)\(preset.addressHint)"
                        }
                    } label: {
                        HStack(spacing: 4) {
                            Image(systemName: "network")
                                .font(.system(size: 10))
                            Text(preset.label)
                                .font(VersyxTheme.mono(10, weight: .medium))
                        }
                        .foregroundStyle(VersyxTheme.textSecondary)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 5)
                        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusXS).fill(VersyxTheme.surface))
                        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusXS).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                }
                Spacer()
            }
        }
    }

    // MARK: - Protocol & Endpoint

    private var protocolAndEndpointSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            VersyxSectionHeader(title: "PC & Connection")

            Picker("Protocol", selection: $selectedProtocol) {
                ForEach(RemoteProtocol.allCases, id: \.self) { proto in
                    Text(proto.shortSegmentLabel).tag(proto)
                }
            }
            .pickerStyle(.segmented)
            .onChange(of: selectedProtocol) { oldVal, newVal in
                if portText == String(oldVal.defaultPort) || portText.isEmpty {
                    portText = String(newVal.defaultPort)
                }
            }

            styledField("Display Name", text: $name, placeholder: "Workstation-01")
            HStack(spacing: 8) {
                styledField("Hostname / IP", text: $hostname, placeholder: "192.0.2.10 or 100.64.0.5", mono: true)
                styledField("Port", text: $portText, placeholder: String(selectedProtocol.defaultPort), mono: true)
                    .frame(width: 92)
                    .keyboardType(.numberPad)
            }
            styledField("Description (optional)", text: $hostDescription, placeholder: "Studio PC / Build Server")

            if selectedProtocol == .native {
                VStack(alignment: .leading, spacing: 6) {
                    Text("CONNECTION MODE")
                        .font(VersyxTheme.mono(10, weight: .semibold))
                        .foregroundStyle(VersyxTheme.textMuted)
                    Picker("Transport", selection: $transportMode) {
                        ForEach(NativeTransportPreference.allCases, id: \.self) { pref in
                            Text(pref.shortLabel).tag(pref)
                        }
                    }
                    .pickerStyle(.segmented)
                }
            }
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).fill(VersyxTheme.card))
        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
    }

    // MARK: - Credentials & TLS Pinning

    private var credentialsSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                VersyxSectionHeader(title: selectedProtocol == .native ? "Access Token & Verification" : "Credentials")
                Button(showSecretFields ? "Hide" : "Show") {
                    showSecretFields.toggle()
                }
                .font(VersyxTheme.mono(10, weight: .medium))
                .foregroundStyle(VersyxTheme.textMuted)
            }

            if selectedProtocol == .rdp {
                styledField("Username", text: $username, placeholder: "Administrator", mono: true)
                styledField("Domain (optional)", text: $domain, placeholder: "WORKGROUP", mono: true)
            }

            styledSecretField(
                selectedProtocol == .native ? "Access Token" : "Password",
                text: $passwordOrToken,
                placeholder: selectedProtocol == .native ? "VXD-..." : "Password",
                revealed: showSecretFields
            )

            if selectedProtocol == .native {
                styledField(
                    "Certificate Fingerprint (optional)",
                    text: $pinnedCertSha256,
                    placeholder: "Filled automatically from QR code",
                    mono: true
                )
            } else if selectedProtocol == .rdp {
                Picker("RDP Security", selection: $rdpSecurity) {
                    ForEach(RdpSecurityMode.allCases, id: \.self) { sec in
                        Text(sec.label).tag(sec)
                    }
                }
                .tint(VersyxTheme.textPrimary)

                Toggle("Allow untrusted RDP certificate", isOn: $ignoreCert)
                    .font(VersyxTheme.ui(12))
                    .foregroundStyle(VersyxTheme.textSecondary)
                    .tint(VersyxTheme.liveGreen)
            }
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).fill(VersyxTheme.card))
        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
    }

    // MARK: - Wake-on-LAN

    private var wakeOnLanSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            VersyxSectionHeader(title: "Wake-on-LAN (Optional)")
            HStack(spacing: 8) {
                styledField("MAC Address", text: $macAddress, placeholder: "AA:BB:CC:DD:EE:FF", mono: true)
                styledField("Broadcast Override", text: $wolBroadcast, placeholder: "Auto LAN", mono: true)
            }
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).fill(VersyxTheme.card))
        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
    }

    // MARK: - Collapsible SSH Jump Host / Bastion

    private var sshBastionSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            Button {
                withAnimation(.easeOut(duration: 0.16)) {
                    sshExpanded.toggle()
                }
            } label: {
                HStack {
                    VersyxSectionHeader(title: "SSH Jump Host (Optional)")
                    if sshEnabled {
                        VersyxBadge(text: "ENABLED", tint: VersyxTheme.accentSky)
                    }
                    Image(systemName: sshExpanded ? "chevron.up" : "chevron.down")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(VersyxTheme.textMuted)
                }
            }
            .buttonStyle(.plain)

            if sshExpanded {
                Toggle("Connect through an SSH jump host", isOn: $sshEnabled)
                    .font(VersyxTheme.ui(12, weight: .medium))
                    .foregroundStyle(VersyxTheme.textPrimary)
                    .tint(VersyxTheme.liveGreen)

                if sshEnabled {
                    HStack(spacing: 8) {
                        styledField("Jump Host", text: $sshJumpHost, placeholder: "203.0.113.5", mono: true)
                        styledField("Port", text: $sshJumpPortText, placeholder: "22", mono: true)
                            .frame(width: 78)
                            .keyboardType(.numberPad)
                    }
                    styledField("SSH Username", text: $sshUsername, placeholder: "ops", mono: true)

                    Picker("SSH Auth", selection: $sshAuthMethod) {
                        ForEach(SshAuthKind.allCases, id: \.self) { kind in
                            Text(kind.label).tag(kind)
                        }
                    }
                    .pickerStyle(.segmented)

                    if sshAuthMethod == .privateKey {
                        HStack {
                            Text("Private Key (stored securely on this device)")
                                .font(VersyxTheme.ui(11))
                                .foregroundStyle(VersyxTheme.textMuted)
                            Spacer()
                            Button("Import Key…") {
                                showPemImporter = true
                            }
                            .buttonStyle(VersyxChromeButtonStyle(variant: .secondary, compact: true))
                        }

                        TextEditor(text: $sshPrivateKeyPem)
                            .autocorrectionDisabled()
                            .textInputAutocapitalization(.never)
                            .font(VersyxTheme.mono(10))
                            .foregroundStyle(VersyxTheme.textPrimary)
                            .scrollContentBackground(.hidden)
                            .frame(height: 82)
                            .padding(6)
                            .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.input))
                            .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(VersyxTheme.hairline, lineWidth: 1))

                        styledSecretField("Key Passphrase (optional)", text: $sshKeyPassphrase, placeholder: "Passphrase", revealed: showSecretFields)
                    } else {
                        styledSecretField("SSH Password", text: $sshPassword, placeholder: "Password", revealed: showSecretFields)
                    }

                    HStack(alignment: .bottom, spacing: 8) {
                        styledField("Server Fingerprint (optional)", text: $sshPinnedHostKey, placeholder: "SHA256:...", mono: true)
                        Button {
                            Task { await probeSshHostKeyNow() }
                        } label: {
                            if isProbingSshKey {
                                ProgressView().scaleEffect(0.75).tint(VersyxTheme.textPrimary)
                            } else {
                                Text("Verify Key")
                            }
                        }
                        .buttonStyle(VersyxChromeButtonStyle(variant: .secondary, compact: true))
                        .disabled(sshJumpHost.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || isProbingSshKey)
                    }

                    Toggle("Trust saved SSH hosts", isOn: $sshUseKnownHosts)
                        .font(VersyxTheme.ui(12))
                        .foregroundStyle(VersyxTheme.textSecondary)
                        .tint(VersyxTheme.liveGreen)
                }
            }
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).fill(VersyxTheme.card))
        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
    }

    // MARK: - Options & Tags

    private var optionsAndTagsSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            VersyxSectionHeader(title: "Options & Tags")
            styledField("Tags (comma-separated)", text: $tagsText, placeholder: "work, studio, gpu")

            Toggle("Stream remote audio", isOn: $enableAudio)
                .font(VersyxTheme.ui(12))
                .foregroundStyle(VersyxTheme.textSecondary)
                .tint(VersyxTheme.liveGreen)

            if selectedProtocol == .native {
                Toggle(isOn: $enableMobileAbr) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Save mobile data on cellular")
                            .font(VersyxTheme.ui(12, weight: .medium))
                            .foregroundStyle(VersyxTheme.textPrimary)
                        Text("Lowers video bandwidth on 4G/5G to keep connections responsive. Uses full quality on Wi-Fi.")
                            .font(VersyxTheme.ui(11))
                            .foregroundStyle(VersyxTheme.textMuted)
                    }
                }
                .tint(VersyxTheme.liveGreen)
            }
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).fill(VersyxTheme.card))
        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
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
                sshExpanded = ssh.enabled
                sshJumpHost = ssh.jumpHost
                sshJumpPortText = String(ssh.jumpPort)
                sshUsername = ssh.username
                sshAuthMethod = ssh.authMethod
                sshPinnedHostKey = ssh.pinnedHostKeySha256 ?? ""
                sshUseKnownHosts = ssh.useKnownHosts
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
                errorMessage = "Could not load saved credentials for this PC. Saving is disabled so your existing login details aren't overwritten."
            }

            // When re-scanning a QR code for an already saved host, overlay the fresh endpoint,
            // token, and pinned fingerprint while preserving existing tags, WOL MAC, and SSH config.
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
        infoMessage = "Selected nearby host \(host.name) (\(host.ip):\(host.port))."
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
            infoMessage = "Verified server fingerprint for \(probe.jumpHost)."
        } catch {
            errorMessage = "Couldn't verify SSH server: \(error.localizedDescription)"
        }
    }

    private func importPemKey(_ result: Result<[URL], Error>) {
        switch result {
        case .failure(let err):
            errorMessage = "Could not import PEM key: \(err.localizedDescription)"
        case .success(let urls):
            guard let url = urls.first else { return }
            let accessed = url.startAccessingSecurityScopedResource()
            defer { if accessed { url.stopAccessingSecurityScopedResource() } }
            do {
                let data = try Data(contentsOf: url)
                guard data.count <= SavedHostSecrets.maxSshPrivateKeyBytes else {
                    errorMessage = "Private key file is too large (maximum 1 MB)."
                    return
                }
                guard let pem = String(data: data, encoding: .utf8), !pem.isEmpty else {
                    errorMessage = "Selected file isn't a valid private key."
                    return
                }
                sshPrivateKeyPem = pem
                infoMessage = "Loaded private key (\(url.lastPathComponent))."
            } catch {
                errorMessage = "Failed reading PEM file: \(error.localizedDescription)"
            }
        }
    }

    private func saveTarget() {
        errorMessage = nil
        let cleanHost = hostname.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanHost.isEmpty else {
            errorMessage = "Hostname or IP address is required."
            return
        }
        guard let port = UInt16(portText.trimmingCharacters(in: .whitespacesAndNewlines)), port > 0 else {
            errorMessage = "Port must be between 1 and 65535."
            return
        }

        let sshMeta: SshTunnelMetadata?
        if sshEnabled {
            let jh = sshJumpHost.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !jh.isEmpty else {
                errorMessage = "SSH jump host is required when SSH tunneling is enabled."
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

        let secrets = SavedHostSecrets(
            passwordOrToken: passwordOrToken,
            sshPassword: sshEnabled && sshAuthMethod == .password ? sshPassword : nil,
            sshPrivateKeyPem: sshEnabled && sshAuthMethod == .privateKey ? sshPrivateKeyPem : nil,
            sshKeyPassphrase: sshEnabled && sshAuthMethod == .privateKey ? sshKeyPassphrase : nil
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
        passwordOrToken = ""
        sshPassword = ""
        sshPrivateKeyPem = ""
        sshKeyPassphrase = ""
    }

    // MARK: - Form Helpers

    private func styledField(_ label: String, text: Binding<String>, placeholder: String, mono: Bool = false) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label)
                .font(VersyxTheme.ui(11, weight: .medium))
                .foregroundStyle(VersyxTheme.textMuted)
            TextField(placeholder, text: text)
                .textFieldStyle(.plain)
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
                .font(mono ? VersyxTheme.mono(13) : VersyxTheme.ui(13))
                .foregroundStyle(VersyxTheme.textPrimary)
                .padding(.horizontal, 10)
                .padding(.vertical, 9)
                .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.input))
                .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
        }
    }

    private func styledSecretField(_ label: String, text: Binding<String>, placeholder: String, revealed: Bool) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label)
                .font(VersyxTheme.ui(11, weight: .medium))
                .foregroundStyle(VersyxTheme.textMuted)
            Group {
                if revealed {
                    TextField(placeholder, text: text)
                } else {
                    SecureField(placeholder, text: text)
                }
            }
            .textFieldStyle(.plain)
            .autocorrectionDisabled()
            .textInputAutocapitalization(.never)
            .font(VersyxTheme.mono(13))
            .foregroundStyle(VersyxTheme.textPrimary)
            .padding(.horizontal, 10)
            .padding(.vertical, 9)
            .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.input))
            .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
        }
    }

    private func statusBanner(_ text: String, tint: Color, icon: String) -> some View {
        HStack(spacing: 8) {
            Image(systemName: icon).foregroundStyle(tint)
            Text(text).font(VersyxTheme.ui(12, weight: .medium)).foregroundStyle(VersyxTheme.textPrimary)
            Spacer()
        }
        .padding(10)
        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(tint.opacity(0.12)))
        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(tint.opacity(0.4), lineWidth: 1))
    }
}
