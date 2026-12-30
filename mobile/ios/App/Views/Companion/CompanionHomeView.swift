import SwiftUI
import VersyxDeskLogic

/// Mobile AI Co-Pilot Companion tab: multi-desktop switcher, `versyxdesk://companion?...` QR/URI
/// pairing, live TLS 1.3 + mutual HMAC bridge status, fail-closed `423`/`4423` Desktop Vault Locked
/// state, Pending Approvals with Ghost Action Previews, active multi-agent runs + Take Over +
/// Stop All + Shared Board, Per-Host Threads, Playbooks, and Region Watcher Alerts.
struct CompanionHomeView: View {
    @ObservedObject var companionStore: CompanionStore
    @ObservedObject var missionStore: MissionControlStore
    let onScanQR: () -> Void

    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var selectedThreadId: String?
    @State private var selectedPlaybook: CompanionPlaybookDTO?
    @State private var selectedBoardSession: CompanionSessionDTO?
    @State private var showPairManualSheet: Bool = false
    @State private var manualPairUri: String = ""
    @State private var pairingNameDraft: String = ""
    @State private var pairError: String?

    var body: some View {
        NavigationStack {
            ZStack {
                VersyxTheme.stage.ignoresSafeArea()

                ScrollView {
                    VStack(alignment: .leading, spacing: 14) {
                        if companionStore.companions.isEmpty {
                            emptyCompanionCard
                        } else {
                            pairedDesktopHeader
                            connectionStatusSection
                            if companionStore.connectionState.isVaultLocked {
                                desktopVaultLockedBanner
                            } else if companionStore.connectionState.isConnected {
                                approvalsSection
                                activeRunsSection
                                threadsSection
                                playbooksSection
                                alertsSection
                            }
                        }
                    }
                    .padding(.horizontal, 16)
                    .padding(.top, 10)
                    .padding(.bottom, 84)
                }
                .refreshable {
                    if companionStore.connectionState.isConnected {
                        await companionStore.refreshAll()
                    } else {
                        await companionStore.connect()
                    }
                }
            }
            .navigationTitle(l10n.tr(.navCompanion, fallback: "AI Co-Pilot"))
            .navigationBarTitleDisplayMode(.large)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    HStack(spacing: 12) {
                        Button(action: onScanQR) {
                            Image(systemName: "qrcode.viewfinder")
                                .foregroundStyle(VersyxTheme.textPrimary)
                        }
                        Button {
                            manualPairUri = ""
                            pairError = nil
                            showPairManualSheet = true
                        } label: {
                            Image(systemName: "plus")
                                .foregroundStyle(VersyxTheme.textPrimary)
                        }
                    }
                }
            }
        }
        .sheet(isPresented: Binding(
            get: { companionStore.pendingPairingDraft != nil || showPairManualSheet },
            set: { open in
                if !open {
                    companionStore.pendingPairingDraft = nil
                    showPairManualSheet = false
                }
            }
        )) {
            companionPairingSheet
        }
        .sheet(isPresented: Binding(
            get: { selectedThreadId != nil },
            set: { if !$0 { selectedThreadId = nil } }
        )) {
            if let tid = selectedThreadId {
                CompanionThreadView(
                    companionStore: companionStore,
                    threadId: tid,
                    activeSessionId: companionStore.summary?.sessions.first?.sessionId
                )
                .environmentObject(vault)
            }
        }
        .sheet(item: $selectedPlaybook) { pb in
            PlaybookRunnerSheet(
                companionStore: companionStore,
                playbook: pb,
                defaultSessionId: companionStore.summary?.sessions.first?.sessionId
            )
            .environmentObject(vault)
        }
        .sheet(item: $selectedBoardSession) { sess in
            CompanionBoardView(
                companionStore: companionStore,
                sessionId: sess.sessionId,
                hostName: sess.hostName
            )
            .environmentObject(vault)
        }
        .onChange(of: vault.isLocked) { _, locked in
            if locked {
                selectedThreadId = nil
                selectedPlaybook = nil
                selectedBoardSession = nil
                showPairManualSheet = false
            }
        }
    }

    private var emptyCompanionCard: some View {
        VStack(spacing: 16) {
            Image(systemName: "sparkles.rectangle.stack")
                .font(.system(size: 34, weight: .light))
                .foregroundStyle(VersyxTheme.textMuted)

            Text(l10n.tr(.companionEmptyTitle, fallback: "Pair Your VersyxDesk Desktop"))
                .font(VersyxTheme.ui(16, weight: .semibold))
                .foregroundStyle(VersyxTheme.textPrimary)

            Text(
                l10n.tr(
                    .companionEmptySubtitle,
                    fallback: "Pair with the VersyxDesk desktop app on your PC to chat with AI agents, run Playbooks, and approve actions from your phone."
                )
            )
            .font(VersyxTheme.ui(13))
            .foregroundStyle(VersyxTheme.textSecondary)
            .multilineTextAlignment(.center)

            VStack(alignment: .leading, spacing: 8) {
                companionSetupStep(number: "1", text: "Open the VersyxDesk app on your Windows PC (not VersyxDesk Host)")
                companionSetupStep(number: "2", text: "Go to Security Vault → Mobile Companion")
                companionSetupStep(number: "3", text: "Turn it on and scan the QR code below")
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.surface))
            .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(VersyxTheme.hairlineSubtle, lineWidth: 1))

            HStack(spacing: 6) {
                VersyxBadge(text: "AGENT CHAT")
                VersyxBadge(text: "PLAYBOOKS")
                VersyxBadge(text: "APPROVALS")
            }

            HStack(spacing: 10) {
                Button(action: onScanQR) {
                    Label(l10n.tr(.qrScanQr, fallback: "Scan QR Code"), systemImage: "qrcode.viewfinder")
                }
                .buttonStyle(VersyxChromeButtonStyle(variant: .primary))

                Button {
                    showPairManualSheet = true
                } label: {
                    Label(l10n.tr(.companionPairDesktop, fallback: "Pair Desktop"), systemImage: "link")
                }
                .buttonStyle(VersyxChromeButtonStyle(variant: .secondary))
            }
            .padding(.top, 2)
        }
        .padding(22)
        .frame(maxWidth: .infinity)
        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).fill(VersyxTheme.card))
        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
        .padding(.top, 10)
    }

    private func companionSetupStep(number: String, text: String) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Text(number)
                .font(VersyxTheme.mono(10, weight: .semibold))
                .foregroundStyle(VersyxTheme.textPrimary)
                .frame(width: 18, height: 18)
                .background(Circle().fill(VersyxTheme.active))
            Text(text)
                .font(VersyxTheme.ui(12))
                .foregroundStyle(VersyxTheme.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var pairedDesktopHeader: some View {
        HStack(spacing: 8) {
            Menu {
                ForEach(companionStore.companions) { item in
                    Button {
                        companionStore.selectedCompanionId = item.id
                        Task { await companionStore.connect(companionId: item.id) }
                    } label: {
                        HStack {
                            Text("\(item.name) (\(item.endpointDisplay))")
                            if item.id == companionStore.selectedCompanion?.id {
                                Image(systemName: "checkmark")
                            }
                        }
                    }
                }
                if let current = companionStore.selectedCompanion {
                    Divider()
                    Button(role: .destructive) {
                        Task { await companionStore.deleteCompanion(id: current.id) }
                    } label: {
                        Label("Unpair \(current.name)", systemImage: "trash")
                    }
                }
            } label: {
                HStack(spacing: 8) {
                    Circle()
                        .fill(statusDotColor)
                        .frame(width: 8, height: 8)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(companionStore.selectedCompanion?.name ?? l10n.tr(.companionPairedDesktops, fallback: "Desktop"))
                            .font(VersyxTheme.ui(14, weight: .semibold))
                            .foregroundStyle(VersyxTheme.textPrimary)
                        if let ep = companionStore.selectedCompanion?.endpointDisplay {
                            Text(ep)
                                .font(VersyxTheme.mono(10))
                                .foregroundStyle(VersyxTheme.textMuted)
                        }
                    }
                    Spacer()
                    Image(systemName: "chevron.up.chevron.down")
                        .font(.system(size: 11))
                        .foregroundStyle(VersyxTheme.textMuted)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.card))
                .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
            }

            if companionStore.connectionState.isConnected {
                Button("Disconnect") {
                    Task { await companionStore.disconnect(logoutRemote: false) }
                }
                .buttonStyle(VersyxChromeButtonStyle(variant: .secondary, compact: true))
            } else {
                Button("Connect") {
                    Task { await companionStore.connect() }
                }
                .buttonStyle(VersyxChromeButtonStyle(variant: .primary, compact: true))
            }
        }
    }

    @ViewBuilder
    private var connectionStatusSection: some View {
        switch companionStore.connectionState {
        case .connecting:
            HStack(spacing: 8) {
                ProgressView().tint(VersyxTheme.textPrimary)
                Text("Connecting securely to your desktop…")
                    .font(VersyxTheme.ui(12))
                    .foregroundStyle(VersyxTheme.textSecondary)
            }
        case .failed(let msg):
            Text(msg)
                .font(VersyxTheme.mono(11))
                .foregroundStyle(VersyxTheme.errorRed)
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.errorRed.opacity(0.1)))
        default:
            EmptyView()
        }
    }

    private var desktopVaultLockedBanner: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Image(systemName: "lock.fill")
                    .foregroundStyle(VersyxTheme.warningAmber)
                Text(l10n.tr(.companionDesktopVaultLocked, fallback: "Desktop Security Vault Locked"))
                    .font(VersyxTheme.ui(14, weight: .semibold))
                    .foregroundStyle(VersyxTheme.warningAmber)
            }
            Text("VersyxDesk is locked on your PC. Unlock it there, then tap Reconnect.")
                .font(VersyxTheme.ui(12))
                .foregroundStyle(VersyxTheme.textSecondary)
            Button("Reconnect") {
                Task { await companionStore.connect() }
            }
            .buttonStyle(VersyxChromeButtonStyle(variant: .amber, compact: true))
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).fill(VersyxTheme.card))
        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).strokeBorder(VersyxTheme.warningAmber.opacity(0.55), lineWidth: 1))
    }

    @ViewBuilder
    private var approvalsSection: some View {
        let approvals = companionStore.pendingApprovals
        if !approvals.isEmpty {
            VStack(alignment: .leading, spacing: 10) {
                VersyxSectionHeader(
                    title: l10n.trPlural(
                        .companionPendingApprovals,
                        count: UInt64(approvals.count),
                        fallbackSingular: "{count} pending approval",
                        fallbackPlural: "{count} pending approvals"
                    ),
                    count: approvals.count
                )

                ForEach(approvals) { approval in
                    VStack(alignment: .leading, spacing: 10) {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(approval.label)
                                    .font(VersyxTheme.ui(14, weight: .semibold))
                                    .foregroundStyle(VersyxTheme.textPrimary)
                                Text("\(approval.hostName) · \(approval.actionSummary)")
                                    .font(VersyxTheme.mono(11))
                                    .foregroundStyle(VersyxTheme.textSecondary)
                                    .lineLimit(2)
                            }
                            Spacer()
                            VersyxBadge(
                                text: approval.kind == .mcpCall ? "MCP" : "AGENT",
                                tint: VersyxTheme.warningAmber
                            )
                        }

                        if let violation = approval.guardrailViolation, !violation.isEmpty {
                            Text("Guardrail: \(violation)")
                                .font(VersyxTheme.mono(11))
                                .foregroundStyle(VersyxTheme.warningAmber)
                        }

                        GhostActionPreviewView(
                            approval: approval,
                            snapshot: companionStore.snapshotsBySession[approval.sessionId]
                        )
                        .task(id: approval.id) {
                            _ = await companionStore.loadSnapshot(sessionId: approval.sessionId, maxWidth: 1280)
                        }

                        HStack(spacing: 10) {
                            Button {
                                Task { await companionStore.resolveApproval(approval, approved: true) }
                            } label: {
                                Label(l10n.tr(.companionApprove, fallback: "Approve"), systemImage: "checkmark")
                                    .frame(maxWidth: .infinity)
                            }
                            .buttonStyle(VersyxChromeButtonStyle(variant: .primary))

                            Button {
                                Task { await companionStore.resolveApproval(approval, approved: false) }
                            } label: {
                                Label(l10n.tr(.companionDeny, fallback: "Deny"), systemImage: "xmark")
                                    .frame(maxWidth: .infinity)
                            }
                            .buttonStyle(VersyxChromeButtonStyle(variant: .destructive))
                        }
                    }
                    .padding(12)
                    .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).fill(VersyxTheme.card))
                    .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).strokeBorder(VersyxTheme.hairlineStrong, lineWidth: 1))
                }
            }
        }
    }

    @ViewBuilder
    private var activeRunsSection: some View {
        let sessions = companionStore.summary?.sessions ?? []
        let runs = companionStore.activeRuns
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                VersyxSectionHeader(title: "Live Sessions & Agents", count: runs.count)
                Spacer()
                if !runs.isEmpty {
                    Button(l10n.tr(.companionStopAllRuns, fallback: "Stop All")) {
                        Task { await companionStore.stopRuns(all: true) }
                    }
                    .buttonStyle(VersyxChromeButtonStyle(variant: .destructive, compact: true))
                }
            }

            if sessions.isEmpty {
                Text("No remote desktop sessions are open on your PC right now.")
                    .font(VersyxTheme.ui(12))
                    .foregroundStyle(VersyxTheme.textMuted)
            } else {
                ForEach(sessions) { sess in
                    VStack(alignment: .leading, spacing: 8) {
                        HStack {
                            Circle().fill(sess.connected ? VersyxTheme.liveGreen : VersyxTheme.textDim).frame(width: 7, height: 7)
                            Text(sess.hostName)
                                .font(VersyxTheme.ui(14, weight: .semibold))
                                .foregroundStyle(VersyxTheme.textPrimary)
                            Spacer()
                            if let mode = sess.controlMode {
                                VersyxBadge(text: mode.uppercased(), tint: VersyxTheme.textSecondary)
                            }
                        }

                        HStack(spacing: 8) {
                            Button("Shared Board") {
                                selectedBoardSession = sess
                            }
                            .buttonStyle(VersyxChromeButtonStyle(variant: .secondary, compact: true))

                            Button("Take Over") {
                                Task { await companionStore.takeOverSession(sessionId: sess.sessionId) }
                            }
                            .buttonStyle(VersyxChromeButtonStyle(variant: .amber, compact: true))
                        }
                    }
                    .padding(12)
                    .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).fill(VersyxTheme.card))
                    .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
                }
            }

            ForEach(runs) { run in
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            Text(run.agentLabel ?? "Agent")
                                .font(VersyxTheme.mono(11, weight: .semibold))
                                .foregroundStyle(VersyxTheme.liveGreen)
                            Text("· \(run.status)")
                                .font(VersyxTheme.mono(10))
                                .foregroundStyle(VersyxTheme.textMuted)
                        }
                        if let goal = run.goal {
                            Text(goal)
                                .font(VersyxTheme.ui(12))
                                .foregroundStyle(VersyxTheme.textPrimary)
                                .lineLimit(2)
                        }
                    }
                    Spacer()
                    Button("Stop") {
                        Task { await companionStore.stopRuns(sessionId: run.sessionId, runId: run.runId, all: false) }
                    }
                    .buttonStyle(VersyxChromeButtonStyle(variant: .destructive, compact: true))
                }
                .padding(10)
                .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.surface))
                .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
            }
        }
    }

    private var threadsSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                VersyxSectionHeader(title: "Threads", count: companionStore.threads.count)
                Spacer()
                if let hostId = companionStore.summary?.hosts.first?.id {
                    Button {
                        Task {
                            if let created = await companionStore.createThread(hostId: hostId, title: nil) {
                                selectedThreadId = created.id
                            }
                        }
                    } label: {
                        Label("New", systemImage: "plus")
                    }
                    .buttonStyle(VersyxChromeButtonStyle(variant: .secondary, compact: true))
                }
            }

            if companionStore.threads.isEmpty {
                Text("No AI Co-Pilot threads yet.")
                    .font(VersyxTheme.ui(12))
                    .foregroundStyle(VersyxTheme.textMuted)
            } else {
                ForEach(companionStore.threads.prefix(12)) { thread in
                    Button {
                        selectedThreadId = thread.id
                    } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(thread.title)
                                    .font(VersyxTheme.ui(13, weight: .medium))
                                    .foregroundStyle(VersyxTheme.textPrimary)
                                    .lineLimit(1)
                                if let preview = thread.lastMessagePreview {
                                    Text(preview)
                                        .font(VersyxTheme.ui(11))
                                        .foregroundStyle(VersyxTheme.textMuted)
                                        .lineLimit(1)
                                }
                            }
                            Spacer()
                            Image(systemName: "chevron.right")
                                .font(.system(size: 11))
                                .foregroundStyle(VersyxTheme.textDim)
                        }
                        .padding(11)
                        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.card))
                        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }

    @ViewBuilder
    private var playbooksSection: some View {
        if !companionStore.playbooks.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                VersyxSectionHeader(title: "Playbooks", count: companionStore.playbooks.count)
                ForEach(companionStore.playbooks.prefix(12)) { pb in
                    Button {
                        selectedPlaybook = pb
                    } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(pb.name)
                                    .font(VersyxTheme.ui(13, weight: .medium))
                                    .foregroundStyle(VersyxTheme.textPrimary)
                                if let desc = pb.description {
                                    Text(desc)
                                        .font(VersyxTheme.ui(11))
                                        .foregroundStyle(VersyxTheme.textMuted)
                                        .lineLimit(1)
                                }
                            }
                            Spacer()
                            Image(systemName: "play.circle")
                                .foregroundStyle(VersyxTheme.liveGreen)
                        }
                        .padding(11)
                        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.card))
                        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }

    @ViewBuilder
    private var alertsSection: some View {
        if !companionStore.recentAlerts.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                VersyxSectionHeader(title: "Region Watcher Alerts", count: companionStore.recentAlerts.count)
                ForEach(companionStore.recentAlerts.prefix(10)) { alert in
                    VStack(alignment: .leading, spacing: 3) {
                        HStack {
                            Text(alert.watcherName ?? "Watcher")
                                .font(VersyxTheme.mono(11, weight: .semibold))
                                .foregroundStyle(VersyxTheme.warningAmber)
                            Spacer()
                            if let host = alert.hostName {
                                Text(host)
                                    .font(VersyxTheme.mono(10))
                                    .foregroundStyle(VersyxTheme.textMuted)
                            }
                        }
                        Text(alert.summary)
                            .font(VersyxTheme.ui(12))
                            .foregroundStyle(VersyxTheme.textPrimary)
                    }
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.surface))
                    .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
                }
            }
        }
    }

    private var companionPairingSheet: some View {
        NavigationStack {
            Form {
                if let draft = companionStore.pendingPairingDraft {
                    Section("Paired Desktop") {
                        TextField("Desktop Name", text: $pairingNameDraft)
                        LabeledContent("Address", value: "\(draft.host):\(draft.port)")
                        LabeledContent("Certificate Fingerprint", value: String(draft.fingerprintSha256.prefix(20)) + "…")
                            .font(VersyxTheme.mono(11))
                    }
                    .listRowBackground(VersyxTheme.surface)
                } else {
                    Section("Paste Pairing Link") {
                        TextField("versyxdesk://companion?...", text: $manualPairUri, axis: .vertical)
                            .font(VersyxTheme.mono(12))
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        TextField("Optional Display Name", text: $pairingNameDraft)
                    }
                    .listRowBackground(VersyxTheme.surface)
                }

                if let err = pairError {
                    Section {
                        Text(err).foregroundStyle(VersyxTheme.errorRed).font(VersyxTheme.mono(11))
                    }
                    .listRowBackground(VersyxTheme.surface)
                }
            }
            .scrollContentBackground(.hidden)
            .background(VersyxTheme.stage)
            .navigationTitle(l10n.tr(.companionPairDesktop, fallback: "Pair Desktop"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") {
                        companionStore.pendingPairingDraft = nil
                        showPairManualSheet = false
                    }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save & Connect") {
                        savePairing()
                    }
                }
            }
        }
        .preferredColorScheme(.dark)
        .onAppear {
            if let draft = companionStore.pendingPairingDraft {
                pairingNameDraft = draft.name ?? draft.host
            }
        }
        .overlay {
            if vault.isLocked || vault.isAppPrivacyVeilActive {
                VersyxTheme.stage.ignoresSafeArea()
            }
        }
    }

    private func savePairing() {
        pairError = nil
        do {
            let draft: ParsedCompanionPairing
            if let scanned = companionStore.pendingPairingDraft {
                draft = scanned
            } else {
                let parsed = try missionStore.handleIncomingCompanionUri(manualPairUri)
                guard let parsed else {
                    pairError = "Please paste a valid pairing link from VersyxDesk Desktop."
                    return
                }
                draft = parsed
            }
            let saved = try companionStore.savePairedCompanion(from: draft, customName: pairingNameDraft)
            showPairManualSheet = false
            Task { await companionStore.connect(companionId: saved.id) }
        } catch {
            pairError = error.localizedDescription
        }
    }

    private var statusDotColor: Color {
        switch companionStore.connectionState {
        case .connected: return VersyxTheme.liveGreen
        case .connecting: return VersyxTheme.warningAmber
        case .vaultLocked: return VersyxTheme.warningAmber
        case .failed: return VersyxTheme.errorRed
        case .disconnected: return VersyxTheme.textDim
        }
    }
}
