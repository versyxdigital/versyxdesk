import SwiftUI
import UniformTypeIdentifiers
import VersyxDeskLogic

/// Native iOS Settings-style AI Co-Pilot Companion tab using `.listStyle(.insetGrouped)`,
/// clean paired desktop switcher, fail-closed Desktop Vault Locked state, Ghost Action Previews,
/// multi-agent live runs, Threads, Playbooks, Region Watcher Alerts, and SSH-capable pairing sheet.
struct CompanionHomeView: View {
    @ObservedObject var companionStore: CompanionStore
    @ObservedObject var missionStore: MissionControlStore
    let coreBridge: VersyxCoreBridgeProtocol
    let onScanQR: () -> Void

    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var selectedThreadId: String?
    @State private var pendingThreadIdToOpen: String?
    @State private var selectedPlaybook: CompanionPlaybookDTO?
    @State private var selectedBoardSession: CompanionSessionDTO?
    @State private var showPairManualSheet: Bool = false
    @State private var manualPairUri: String = ""
    @State private var pairingNameDraft: String = ""
    @State private var pairError: String?

    // Optional SSH jump host fields when pairing a Loopback (127.0.0.1 / tunnel=ssh) Companion QR
    @State private var sshJumpHost: String = ""
    @State private var sshJumpPortText: String = "22"
    @State private var sshUsername: String = ""
    @State private var sshAuthMethod: SshAuthKind = .privateKey
    @State private var sshPrivateKeyPem: String = ""
    @State private var sshKeyPassphrase: String = ""
    @State private var sshPassword: String = ""
    @State private var sshPinnedHostKey: String = ""
    @State private var isProbingSshKey: Bool = false
    @State private var showPemImporter: Bool = false

    var body: some View {
        NavigationStack {
            ZStack {
                VersyxTheme.stage.ignoresSafeArea()

                if companionStore.companions.isEmpty {
                    emptyCompanionView
                } else {
                    companionList
                }
            }
            .navigationTitle(l10n.tr(.navCompanion, fallback: "AI Co-Pilot"))
            .navigationBarTitleDisplayMode(.large)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    HStack(spacing: 14) {
                        Button(action: onScanQR) {
                            Image(systemName: "qrcode.viewfinder")
                        }
                        .accessibilityLabel(l10n.tr(.qrScanQr, fallback: "Scan QR code"))

                        Button {
                            resetPairingDraftFields()
                            showPairManualSheet = true
                        } label: {
                            Image(systemName: "plus")
                                .fontWeight(.semibold)
                        }
                        .accessibilityLabel(l10n.tr(.companionPairDesktop, fallback: "Pair Desktop"))
                    }
                }
            }
        }
        .sheet(isPresented: Binding(
            get: { !vault.isLocked && (companionStore.pendingPairingDraft != nil || showPairManualSheet) },
            set: { open in
                if !open {
                    companionStore.pendingPairingDraft = nil
                    showPairManualSheet = false
                    resetPairingDraftFields()
                }
            }
        )) {
            companionPairingSheet
                .environment(\.locale, l10n.swiftUILocale)
        }
        .sheet(isPresented: Binding(
            get: { selectedThreadId != nil },
            set: { if !$0 { selectedThreadId = nil } }
        )) {
            if let tid = selectedThreadId {
                CompanionThreadView(
                    companionStore: companionStore,
                    threadId: tid
                )
                .environmentObject(vault)
                .environmentObject(l10n)
                .environment(\.locale, l10n.swiftUILocale)
            }
        }
        .sheet(item: $selectedPlaybook, onDismiss: {
            if let tid = pendingThreadIdToOpen {
                pendingThreadIdToOpen = nil
                if !vault.isLocked {
                    selectedThreadId = tid
                }
            }
        }) { pb in
            let targetSessionId = pb.hostId.flatMap { companionStore.sessionId(forHostId: $0) }
                ?? companionStore.summary?.sessions.first?.sessionId
            PlaybookRunnerSheet(
                companionStore: companionStore,
                playbook: pb,
                defaultSessionId: targetSessionId,
                onOpenThread: { threadId in
                    pendingThreadIdToOpen = threadId
                }
            )
            .environmentObject(vault)
            .environmentObject(l10n)
            .environment(\.locale, l10n.swiftUILocale)
        }
        .sheet(item: $selectedBoardSession) { sess in
            CompanionBoardView(
                companionStore: companionStore,
                sessionId: sess.sessionId,
                hostName: sess.hostName
            )
            .environmentObject(vault)
            .environmentObject(l10n)
            .environment(\.locale, l10n.swiftUILocale)
        }
        .onChange(of: vault.isLocked) { _, locked in
            if locked {
                selectedThreadId = nil
                pendingThreadIdToOpen = nil
                selectedPlaybook = nil
                selectedBoardSession = nil
                companionStore.pendingPairingDraft = nil
                showPairManualSheet = false
                resetPairingDraftFields()
            }
        }
    }

    // MARK: - Empty State (Native Borderless Hero + Inset-Grouped Setup Steps)

    private var emptyCompanionView: some View {
        List {
            Section {
                VStack(spacing: 14) {
                    Image(systemName: "sparkles")
                        .font(.system(size: 44, weight: .light))
                        .foregroundStyle(.secondary)

                    VStack(spacing: 6) {
                        Text(l10n.tr(.companionEmptyTitle, fallback: "Pair Your VersyxDesk Desktop"))
                            .font(.title3.weight(.semibold))
                            .foregroundStyle(.primary)

                        Text(
                            l10n.tr(
                                .companionEmptySubtitle,
                                fallback: "Pair with the VersyxDesk desktop app on your PC (not VersyxDesk Host) to chat with AI agents, run Playbooks, and approve actions from your phone."
                            )
                        )
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                    }

                    VStack(spacing: 10) {
                        Button(action: onScanQR) {
                            HStack(spacing: 8) {
                                Image(systemName: "qrcode.viewfinder")
                                Text(l10n.tr(.qrScanQr, fallback: "Scan QR Code"))
                                    .lineLimit(1)
                            }
                            .foregroundStyle(.white)
                            .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.large)

                        Button {
                            resetPairingDraftFields()
                            showPairManualSheet = true
                        } label: {
                            HStack(spacing: 8) {
                                Image(systemName: "link")
                                Text(l10n.tr(.qrPasteLink, fallback: "Paste Link"))
                                    .lineLimit(1)
                            }
                            .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(.bordered)
                        .controlSize(.large)
                    }
                    .frame(maxWidth: 280)
                    .padding(.top, 6)
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, 16)
                .listRowBackground(Color.clear)
            }

            Section {
                setupStepRow(number: "1", text: l10n.tr(.companionPairStep1, fallback: "Open the VersyxDesk app on your Windows PC (not VersyxDesk Host)"))
                setupStepRow(number: "2", text: l10n.tr(.companionPairStep2, fallback: "Go to Security Vault → Mobile Companion and choose LAN & Tailscale"))
                setupStepRow(number: "3", text: l10n.tr(.companionPairStep3, fallback: "Turn on Mobile Companion and scan the pairing QR code"))
            } header: {
                sectionTitle(l10n.tr(.companionHowToPair, fallback: "How to pair"))
            }
            .listRowBackground(VersyxTheme.groupedBackground)
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(VersyxTheme.stage)
    }

    private func setupStepRow(number: String, text: String) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Text(number)
                .font(.footnote.weight(.semibold))
                .foregroundStyle(.primary)
                .frame(width: 22, height: 22)
                .background(Circle().fill(VersyxTheme.groupedElevated))
            Text(text)
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.vertical, 2)
    }

    // MARK: - Paired Desktop Inset-Grouped List

    private var companionList: some View {
        List {
            pairedDesktopSection
            connectionFeedbackSection

            if companionStore.connectionState.isVaultLocked {
                desktopVaultLockedSection
            } else if companionStore.connectionState.isConnected {
                if let err = companionStore.errorMessage, !err.isEmpty {
                    Section {
                        HStack(spacing: 10) {
                            Image(systemName: "exclamationmark.triangle.fill")
                                .foregroundStyle(VersyxTheme.errorRed)
                            Text(err)
                                .font(.subheadline)
                                .foregroundStyle(.primary)
                            Spacer()
                            Button {
                                companionStore.errorMessage = nil
                            } label: {
                                Image(systemName: "xmark")
                                    .font(.caption.weight(.semibold))
                                    .foregroundStyle(.secondary)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .listRowBackground(VersyxTheme.groupedBackground)
                }
                approvalsSection
                activeRunsSection
                threadsSection
                playbooksSection
                recentRunsSection
                alertsSection
            }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(VersyxTheme.stage)
        .refreshable {
            if companionStore.connectionState.isConnected {
                await companionStore.refreshAll()
            } else {
                await companionStore.connect()
            }
        }
    }

    private var pairedDesktopSection: some View {
        Section {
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
                        Label(
                            l10n.trFmt(.companionUnpairName, fallback: "Unpair {name}", args: [("name", current.name)]),
                            systemImage: "trash"
                        )
                    }
                }
            } label: {
                HStack(spacing: 12) {
                    ZStack(alignment: .bottomTrailing) {
                        Image(systemName: "desktopcomputer")
                            .font(.system(size: 20, weight: .regular))
                            .foregroundStyle(.primary)
                            .frame(width: 30, height: 26)
                        Circle()
                            .fill(statusDotColor)
                            .frame(width: 9, height: 9)
                            .overlay(Circle().stroke(VersyxTheme.groupedBackground, lineWidth: 1.5))
                            .offset(x: 2, y: 2)
                    }

                    VStack(alignment: .leading, spacing: 2) {
                        Text(companionStore.selectedCompanion?.name ?? l10n.tr(.companionPairedDesktops, fallback: "Desktop"))
                            .font(.body.weight(.medium))
                            .foregroundStyle(.primary)
                        if let ep = companionStore.selectedCompanion?.endpointDisplay {
                            Text(ep)
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                        }
                    }

                    Spacer()

                    Image(systemName: "chevron.up.chevron.down")
                        .font(.footnote)
                        .foregroundStyle(.tertiary)
                }
                .padding(.vertical, 2)
            }
            .buttonStyle(.plain)

            if companionStore.connectionState.isConnected {
                Button(l10n.common(.disconnect, fallback: "Disconnect"), role: .destructive) {
                    Task { await companionStore.disconnect(logoutRemote: false) }
                }
                .frame(minHeight: 34)
            } else {
                Button {
                    Task { await companionStore.connect() }
                } label: {
                    HStack {
                        Text(l10n.tr(.commonConnect, fallback: "Connect"))
                        Spacer()
                        if case .connecting = companionStore.connectionState {
                            ProgressView()
                        }
                    }
                }
                .disabled({
                    if case .connecting = companionStore.connectionState { return true }
                    return false
                }())
                .frame(minHeight: 34)
            }
        } header: {
            sectionTitle(l10n.tr(.companionSectionDesktop, fallback: "Desktop"))
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    @ViewBuilder
    private var connectionFeedbackSection: some View {
        switch companionStore.connectionState {
        case .connecting:
            Section {
                HStack(spacing: 10) {
                    ProgressView()
                    Text(l10n.tr(.companionConnectingDesktop, fallback: "Connecting securely to your desktop…"))
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
            }
            .listRowBackground(VersyxTheme.groupedBackground)

        case .failed(let msg):
            Section {
                Label {
                    Text(msg)
                        .font(.subheadline)
                        .foregroundStyle(.primary)
                } icon: {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(VersyxTheme.errorRed)
                }
            }
            .listRowBackground(VersyxTheme.groupedBackground)

        default:
            EmptyView()
        }
    }

    private var desktopVaultLockedSection: some View {
        Section {
            Label {
                VStack(alignment: .leading, spacing: 4) {
                    Text(l10n.tr(.companionDesktopVaultLocked, fallback: "Desktop Security Vault Locked"))
                        .font(.body.weight(.medium))
                        .foregroundStyle(VersyxTheme.warningAmber)
                    Text(l10n.tr(.companionVaultLockedHelp, fallback: "VersyxDesk is locked on your PC. Unlock it there, then tap Reconnect."))
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
            } icon: {
                Image(systemName: "lock.fill")
                    .foregroundStyle(VersyxTheme.warningAmber)
            }

            Button(l10n.common(.reconnect, fallback: "Reconnect")) {
                Task { await companionStore.connect() }
            }
            .frame(minHeight: 34)
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    @ViewBuilder
    private var approvalsSection: some View {
        let approvals = companionStore.pendingApprovals
        if !approvals.isEmpty {
            Section {
                ForEach(approvals) { approval in
                    VStack(alignment: .leading, spacing: 10) {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(approval.label)
                                    .font(.body.weight(.semibold))
                                    .foregroundStyle(.primary)
                                Text("\(approval.hostName) · \(approval.actionSummary)")
                                    .font(.subheadline)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(2)
                            }
                            Spacer()
                            Text(approval.kind == .mcpCall ? "MCP" : l10n.tr(.companionAgent, fallback: "Agent"))
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(VersyxTheme.warningAmber)
                        }

                        if let violation = approval.guardrailViolation, !violation.isEmpty {
                            Text(l10n.trFmt(.companionGuardrail, fallback: "Guardrail: {violation}", args: [("violation", violation)]))
                                .font(.footnote)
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
                                HStack(spacing: 6) {
                                    Image(systemName: "checkmark")
                                    Text(l10n.tr(.companionApprove, fallback: "Approve"))
                                        .lineLimit(1)
                                }
                                .foregroundStyle(.white)
                                .frame(maxWidth: .infinity)
                            }
                            .buttonStyle(.borderedProminent)
                            .tint(VersyxTheme.liveGreen)

                            Button(role: .destructive) {
                                Task { await companionStore.resolveApproval(approval, approved: false) }
                            } label: {
                                HStack(spacing: 6) {
                                    Image(systemName: "xmark")
                                    Text(l10n.tr(.companionDeny, fallback: "Deny"))
                                        .lineLimit(1)
                                }
                                .frame(maxWidth: .infinity)
                            }
                            .buttonStyle(.bordered)
                        }
                    }
                    .padding(.vertical, 4)
                }
            } header: {
                sectionTitle(
                    l10n.trPlural(
                        .companionPendingApprovals,
                        count: UInt64(approvals.count),
                        fallbackSingular: "{count} pending approval",
                        fallbackPlural: "{count} pending approvals"
                    )
                )
            }
            .listRowBackground(VersyxTheme.groupedBackground)
        }
    }

    @ViewBuilder
    private var activeRunsSection: some View {
        let sessions = companionStore.summary?.sessions ?? []
        let runs = companionStore.activeRuns

        Section {
            if sessions.isEmpty {
                Text(l10n.tr(.companionNoLiveSessions, fallback: "No remote desktop sessions are open on your PC right now."))
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(sessions) { sess in
                    HStack(spacing: 10) {
                        Circle()
                            .fill(sess.connected ? VersyxTheme.liveGreen : Color(uiColor: .systemGray3))
                            .frame(width: 8, height: 8)
                        Text(sess.hostName)
                            .font(.body.weight(.medium))
                            .foregroundStyle(.primary)
                        Spacer()
                        if let mode = sess.controlMode {
                            Text(mode.capitalized)
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                        }
                    }
                    .frame(minHeight: 34)

                    Button {
                        selectedBoardSession = sess
                    } label: {
                        HStack(spacing: 12) {
                            Image(systemName: "note.text")
                                .font(.body)
                                .foregroundStyle(Color.accentColor)
                                .frame(width: 24)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(l10n.tr(.companionSharedBoard, fallback: "Shared Board"))
                                    .font(.body)
                                    .foregroundStyle(.primary)
                                Text(l10n.tr(.companionSharedBoardSub, fallback: "View notes and guide active agents"))
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            Spacer()
                            Image(systemName: "chevron.right")
                                .font(.footnote.weight(.semibold))
                                .foregroundStyle(.tertiary)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .frame(minHeight: 38)

                    Button {
                        Task { await companionStore.takeOverSession(sessionId: sess.sessionId) }
                    } label: {
                        HStack(spacing: 12) {
                            Image(systemName: "hand.raised.fill")
                                .font(.body)
                                .foregroundStyle(VersyxTheme.warningAmber)
                                .frame(width: 24)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(l10n.tr(.companionTakeOver, fallback: "Take Over Control"))
                                    .font(.body)
                                    .foregroundStyle(VersyxTheme.warningAmber)
                                Text(l10n.tr(.companionTakeOverSub, fallback: "Pause agents and switch back to manual control"))
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            Spacer()
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .frame(minHeight: 38)
                }
            }

            ForEach(runs) { run in
                HStack(spacing: 10) {
                    ProgressView()
                        .controlSize(.small)
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            Text(run.agentLabel ?? l10n.tr(.companionAgent, fallback: "Agent"))
                                .font(.subheadline.weight(.semibold))
                                .foregroundStyle(VersyxTheme.liveGreen)
                            if run.stepCount > 0 {
                                Text(l10n.trFmt(.companionStepNum, fallback: "Step {count}", args: [("count", String(run.stepCount))]))
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        if let goal = run.goal {
                            Text(goal)
                                .font(.subheadline)
                                .foregroundStyle(.primary)
                                .lineLimit(2)
                        }
                    }
                    Spacer()
                    if let tid = run.threadId, !tid.isEmpty {
                        Button(l10n.tr(.commonOpen, fallback: "Open")) {
                            selectedThreadId = tid
                        }
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                    }
                    Button(l10n.tr(.commonStop, fallback: "Stop"), role: .destructive) {
                        Task { await companionStore.stopRuns(sessionId: run.sessionId, runId: run.runId, all: false) }
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                }
            }

            if !runs.isEmpty {
                Button(l10n.tr(.companionStopAllRuns, fallback: "Stop All Runs"), role: .destructive) {
                    Task { await companionStore.stopRuns(all: true) }
                }
                .frame(minHeight: 34)
            }
        } header: {
            sectionTitle(l10n.tr(.companionSectionLiveSessions, fallback: "Live sessions & agents"))
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    private var threadsSection: some View {
        Section {
            if companionStore.threads.isEmpty {
                Text(l10n.tr(.companionNoThreads, fallback: "No AI Co-Pilot threads yet."))
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(companionStore.threads.prefix(12)) { thread in
                    Button {
                        selectedThreadId = thread.id
                    } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(thread.title)
                                    .font(.body)
                                    .foregroundStyle(.primary)
                                    .lineLimit(1)
                                if let preview = thread.lastMessagePreview {
                                    Text(preview)
                                        .font(.subheadline)
                                        .foregroundStyle(.secondary)
                                        .lineLimit(1)
                                }
                            }
                            Spacer()
                            Image(systemName: "chevron.right")
                                .font(.footnote.weight(.semibold))
                                .foregroundStyle(.tertiary)
                        }
                    }
                    .buttonStyle(.plain)
                }
            }

            if let hostId = companionStore.preferredThreadHostId {
                Button {
                    Task {
                        if let created = await companionStore.createThread(hostId: hostId, title: nil) {
                            selectedThreadId = created.id
                        }
                    }
                } label: {
                    Label(l10n.tr(.companionNewThread, fallback: "New Thread"), systemImage: "plus")
                }
                .frame(minHeight: 34)
            }
        } header: {
            sectionTitle(l10n.tr(.companionSectionThreads, fallback: "Threads"))
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    @ViewBuilder
    private var recentRunsSection: some View {
        let completed = companionStore.recentCompletedRuns
        if !completed.isEmpty {
            Section {
                ForEach(completed.prefix(5)) { run in
                    let hasThread = (run.threadId?.isEmpty == false)
                    let rowContent = HStack(alignment: .top, spacing: 10) {
                        Image(systemName: run.status == "completed" ? "checkmark.circle.fill" : (run.status == "error" ? "exclamationmark.circle.fill" : "stop.circle.fill"))
                            .font(.body)
                            .foregroundStyle(run.status == "completed" ? VersyxTheme.liveGreen : (run.status == "error" ? VersyxTheme.errorRed : .secondary))
                            .padding(.top, 2)

                        VStack(alignment: .leading, spacing: 3) {
                            Text(run.goal ?? run.agentLabel ?? l10n.tr(.companionAgentRun, fallback: "Agent run"))
                                .font(.subheadline.weight(.medium))
                                .foregroundStyle(.primary)
                                .lineLimit(1)
                            if let summary = run.finalSummary, !summary.isEmpty {
                                Text(summary)
                                    .font(.footnote)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(3)
                            } else if let err = run.error, !err.isEmpty {
                                Text(err)
                                    .font(.footnote)
                                    .foregroundStyle(VersyxTheme.errorRed)
                                    .lineLimit(2)
                            }
                        }
                        Spacer(minLength: 6)
                        if hasThread {
                            Image(systemName: "chevron.right")
                                .font(.footnote.weight(.semibold))
                                .foregroundStyle(.tertiary)
                                .padding(.top, 4)
                        }
                    }
                    .padding(.vertical, 2)
                    .contentShape(Rectangle())

                    if let tid = run.threadId, !tid.isEmpty {
                        Button {
                            selectedThreadId = tid
                        } label: {
                            rowContent
                        }
                        .buttonStyle(.plain)
                    } else {
                        rowContent
                    }
                }
            } header: {
                sectionTitle(l10n.tr(.companionSectionRecentRuns, fallback: "Recent runs"))
            }
            .listRowBackground(VersyxTheme.groupedBackground)
        }
    }

    @ViewBuilder
    private var playbooksSection: some View {
        if !companionStore.playbooks.isEmpty {
            Section {
                ForEach(companionStore.playbooks.prefix(12)) { pb in
                    Button {
                        selectedPlaybook = pb
                    } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(pb.name)
                                    .font(.body)
                                    .foregroundStyle(.primary)
                                if let desc = pb.description {
                                    Text(desc)
                                        .font(.subheadline)
                                        .foregroundStyle(.secondary)
                                        .lineLimit(1)
                                }
                            }
                            Spacer()
                            Image(systemName: "play.circle.fill")
                                .font(.title3)
                                .foregroundStyle(VersyxTheme.liveGreen)
                        }
                    }
                    .buttonStyle(.plain)
                }
            } header: {
                sectionTitle(l10n.tr(.companionSectionPlaybooks, fallback: "Playbooks"))
            }
            .listRowBackground(VersyxTheme.groupedBackground)
        }
    }

    @ViewBuilder
    private var alertsSection: some View {
        if !companionStore.recentAlerts.isEmpty {
            Section {
                ForEach(companionStore.recentAlerts.prefix(10)) { alert in
                    VStack(alignment: .leading, spacing: 4) {
                        HStack {
                            Text(alert.watcherName ?? l10n.tr(.companionWatcher, fallback: "Watcher"))
                                .font(.subheadline.weight(.semibold))
                                .foregroundStyle(VersyxTheme.warningAmber)
                            Spacer()
                            if let host = alert.hostName {
                                Text(host)
                                    .font(.footnote)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        Text(alert.summary)
                            .font(.subheadline)
                            .foregroundStyle(.primary)
                    }
                    .padding(.vertical, 2)
                }
            } header: {
                sectionTitle(l10n.tr(.companionSectionAlerts, fallback: "Region watcher alerts"))
            }
            .listRowBackground(VersyxTheme.groupedBackground)
        }
    }

    // MARK: - Native Inset-Grouped Companion Pairing Sheet

    private var scannedDraftNeedsSsh: Bool {
        guard let draft = companionStore.pendingPairingDraft else { return false }
        let h = draft.host.trimmingCharacters(in: .whitespacesAndNewlines)
        return draft.tunnelSsh || h == "127.0.0.1" || h == "::1" || h.caseInsensitiveCompare("localhost") == .orderedSame
    }

    private var canSavePairing: Bool {
        if let _ = companionStore.pendingPairingDraft {
            if scannedDraftNeedsSsh {
                return !sshJumpHost.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            }
            return true
        }
        return !manualPairUri.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private var companionPairingSheet: some View {
        NavigationStack {
            Form {
                if let draft = companionStore.pendingPairingDraft {
                    Section {
                        VStack(spacing: 10) {
                            ZStack(alignment: .bottomTrailing) {
                                Image(systemName: "desktopcomputer")
                                    .font(.system(size: 46, weight: .light))
                                    .foregroundStyle(.primary)
                                    .padding(.trailing, 6)
                                    .padding(.bottom, 4)

                                Image(systemName: scannedDraftNeedsSsh ? "exclamationmark.circle.fill" : "checkmark.circle.fill")
                                    .font(.system(size: 20, weight: .semibold))
                                    .foregroundStyle(scannedDraftNeedsSsh ? VersyxTheme.warningAmber : VersyxTheme.liveGreen)
                                    .background(Circle().fill(VersyxTheme.stage).padding(1))
                            }

                            VStack(spacing: 4) {
                                Text(pairingNameDraft.isEmpty ? (draft.name ?? draft.host) : pairingNameDraft)
                                    .font(.title2.weight(.bold))
                                    .foregroundStyle(.primary)
                                Text(
                                    scannedDraftNeedsSsh
                                        ? l10n.tr(.companionLoopbackDetected, fallback: "Loopback address detected")
                                        : l10n.tr(.editorPairingAdded, fallback: "Details added from pairing link")
                                )
                                    .font(.subheadline)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 8)
                        .listRowBackground(Color.clear)
                    }

                    if scannedDraftNeedsSsh {
                        Section {
                            Label {
                                Text(l10n.tr(.companionLoopbackHelp, fallback: "Your PC is currently set to Loopback (127.0.0.1), which requires an SSH jump host. For direct Wi-Fi or Tailscale pairing, open VersyxDesk on your PC → Security Vault → Mobile Companion, select LAN & Tailscale, and scan a new QR code — or enter your SSH jump host below."))
                                    .font(.subheadline)
                                    .foregroundStyle(.secondary)
                            } icon: {
                                Image(systemName: "exclamationmark.triangle.fill")
                                    .foregroundStyle(VersyxTheme.warningAmber)
                            }
                        }
                        .listRowBackground(VersyxTheme.groupedBackground)
                    }

                    Section {
                        LabeledContent(l10n.tr(.editorFieldName, fallback: "Name")) {
                            TextField(l10n.tr(.companionSectionDesktop, fallback: "Desktop"), text: $pairingNameDraft)
                                .multilineTextAlignment(.trailing)
                                .foregroundStyle(.secondary)
                        }
                        .frame(minHeight: 34)
                        LabeledContent(l10n.tr(.editorFieldAddress, fallback: "Address"), value: "\(draft.host):\(draft.port)")
                            .frame(minHeight: 34)
                    } header: {
                        sectionTitle(l10n.tr(.companionSectionDesktop, fallback: "Desktop"))
                    }
                    .listRowBackground(VersyxTheme.groupedBackground)

                    if scannedDraftNeedsSsh {
                        companionSshSection
                    }
                } else {
                    Section {
                        TextField("versyxdesk://companion?…", text: $manualPairUri, axis: .vertical)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .lineLimit(2...5)
                        LabeledContent(l10n.tr(.editorFieldName, fallback: "Name")) {
                            TextField(l10n.tr(.commonOptional, fallback: "Optional"), text: $pairingNameDraft)
                                .multilineTextAlignment(.trailing)
                                .foregroundStyle(.secondary)
                        }
                        .frame(minHeight: 34)
                    } header: {
                        sectionTitle(l10n.tr(.companionSectionPairingLink, fallback: "Pairing link"))
                    } footer: {
                        Text(l10n.tr(.companionPairingLinkFooter, fallback: "Copy the pairing link from VersyxDesk on your Windows PC under Security Vault → Mobile Companion."))
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    .listRowBackground(VersyxTheme.groupedBackground)
                }

                if let err = pairError {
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
            }
            .scrollContentBackground(.hidden)
            .background(VersyxTheme.stage)
            .versyxKeyboardDismissBar(dismissLabel: l10n.tr(.sessionShellDismissKeyboard, fallback: "Dismiss keyboard"))
            .navigationTitle(l10n.tr(.companionPairDesktop, fallback: "Pair Desktop"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(l10n.common(.cancel, fallback: "Cancel")) {
                        companionStore.pendingPairingDraft = nil
                        showPairManualSheet = false
                        resetPairingDraftFields()
                    }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(l10n.common(.save, fallback: "Save")) {
                        savePairing()
                    }
                    .fontWeight(.semibold)
                    .disabled(!canSavePairing)
                }
            }
        }
        .preferredColorScheme(.dark)
        .fileImporter(
            isPresented: $showPemImporter,
            allowedContentTypes: [.data, .plainText],
            allowsMultipleSelection: false
        ) { result in
            importCompanionPemKey(result)
        }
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

    private var companionSshSection: some View {
        Section {
            LabeledContent(l10n.tr(.editorFieldJumpHost, fallback: "Jump host")) {
                TextField(l10n.tr(.commonRequired, fallback: "Required"), text: $sshJumpHost)
                    .multilineTextAlignment(.trailing)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .foregroundStyle(.secondary)
            }
            .frame(minHeight: 34)

            LabeledContent(l10n.tr(.editorFieldSshPort, fallback: "SSH port")) {
                TextField("22", text: $sshJumpPortText)
                    .multilineTextAlignment(.trailing)
                    .keyboardType(.numberPad)
                    .foregroundStyle(.secondary)
            }
            .frame(minHeight: 34)

            LabeledContent(l10n.tr(.editorFieldUsername, fallback: "Username")) {
                TextField(l10n.tr(.commonRequired, fallback: "Required"), text: $sshUsername)
                    .multilineTextAlignment(.trailing)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .foregroundStyle(.secondary)
            }
            .frame(minHeight: 34)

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
                        Text(sshPrivateKeyPem.isEmpty ? l10n.tr(.editorImportFile, fallback: "Import file…") : l10n.tr(.editorKeyLoaded, fallback: "Key loaded"))
                            .foregroundStyle(sshPrivateKeyPem.isEmpty ? Color.accentColor : VersyxTheme.liveGreen)
                    }
                }
                .frame(minHeight: 34)

                LabeledContent(l10n.tr(.editorFieldKeyPassphrase, fallback: "Key passphrase")) {
                    SecureField(l10n.tr(.commonOptional, fallback: "Optional"), text: $sshKeyPassphrase)
                        .multilineTextAlignment(.trailing)
                        .foregroundStyle(.secondary)
                }
                .frame(minHeight: 34)
            } else {
                LabeledContent(l10n.tr(.editorFieldSshPassword, fallback: "SSH password")) {
                    SecureField(l10n.tr(.commonRequired, fallback: "Required"), text: $sshPassword)
                        .multilineTextAlignment(.trailing)
                        .foregroundStyle(.secondary)
                }
                .frame(minHeight: 34)
            }

            LabeledContent(l10n.tr(.editorFieldServerFingerprint, fallback: "Server fingerprint")) {
                TextField(l10n.tr(.commonOptional, fallback: "Optional"), text: $sshPinnedHostKey)
                    .multilineTextAlignment(.trailing)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .foregroundStyle(.secondary)
            }
            .frame(minHeight: 34)

            Button {
                Task { await probeCompanionSshKey() }
            } label: {
                HStack {
                    Text(l10n.tr(.editorVerifyServerKey, fallback: "Verify server key"))
                    Spacer()
                    if isProbingSshKey { ProgressView() }
                }
            }
            .disabled(sshJumpHost.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || isProbingSshKey)
            .frame(minHeight: 34)
        } header: {
            sectionTitle(l10n.tr(.editorSshJumpHost, fallback: "SSH jump host"))
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    private func sectionTitle(_ title: String) -> some View {
        Text(title)
            .font(VersyxTheme.sectionHeaderFont)
            .foregroundStyle(.secondary)
            .textCase(nil)
    }

    private func probeCompanionSshKey() async {
        let host = sshJumpHost.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !host.isEmpty else { return }
        let port = UInt16(sshJumpPortText.trimmingCharacters(in: .whitespacesAndNewlines)) ?? 22
        isProbingSshKey = true
        pairError = nil
        defer { isProbingSshKey = false }
        do {
            let probe = try await coreBridge.probeSshHostKey(jumpHost: host, jumpPort: port, timeoutMs: 5000)
            sshPinnedHostKey = probe.fingerprintSha256
        } catch {
            pairError = l10n.trFmt(.editorErrSshVerify, fallback: "Couldn't verify SSH server: {error}", args: [("error", error.localizedDescription)])
        }
    }

    private func importCompanionPemKey(_ result: Result<[URL], Error>) {
        switch result {
        case .failure(let err):
            pairError = l10n.trFmt(.editorErrKeyImport, fallback: "Could not import private key: {error}", args: [("error", err.localizedDescription)])
        case .success(let urls):
            guard let url = urls.first else { return }
            let accessed = url.startAccessingSecurityScopedResource()
            defer { if accessed { url.stopAccessingSecurityScopedResource() } }
            do {
                let handle = try FileHandle(forReadingFrom: url)
                defer { try? handle.close() }
                let data = try handle.read(upToCount: SavedHostSecrets.maxSshPrivateKeyBytes + 1) ?? Data()
                guard data.count <= SavedHostSecrets.maxSshPrivateKeyBytes else {
                    pairError = l10n.tr(.editorErrKeyTooLarge, fallback: "Private key file is too large (maximum 1 MB).")
                    return
                }
                guard let pem = String(data: data, encoding: .utf8), !pem.isEmpty else {
                    pairError = l10n.tr(.editorErrKeyInvalid, fallback: "Selected file isn't a valid private key.")
                    return
                }
                sshPrivateKeyPem = pem
            } catch {
                pairError = l10n.trFmt(.editorErrKeyRead, fallback: "Failed reading private key file: {error}", args: [("error", error.localizedDescription)])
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
                    pairError = l10n.tr(.companionErrInvalidLink, fallback: "Please paste a valid pairing link from VersyxDesk Desktop.")
                    return
                }
                draft = parsed
            }

            let h = draft.host.trimmingCharacters(in: .whitespacesAndNewlines)
            let needsSsh = draft.tunnelSsh || h == "127.0.0.1" || h == "::1" || h.caseInsensitiveCompare("localhost") == .orderedSame
            if companionStore.pendingPairingDraft == nil && needsSsh && sshJumpHost.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                companionStore.pendingPairingDraft = draft
                manualPairUri = ""
                if pairingNameDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    pairingNameDraft = draft.name ?? draft.host
                }
                return
            }
            let sshMeta: SshTunnelMetadata?
            if needsSsh {
                let jh = sshJumpHost.trimmingCharacters(in: .whitespacesAndNewlines)
                let jp = UInt16(sshJumpPortText.trimmingCharacters(in: .whitespacesAndNewlines)) ?? 22
                sshMeta = SshTunnelMetadata(
                    enabled: true,
                    jumpHost: jh,
                    jumpPort: jp,
                    username: sshUsername.trimmingCharacters(in: .whitespacesAndNewlines),
                    authMethod: sshAuthMethod,
                    pinnedHostKeySha256: sshPinnedHostKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : sshPinnedHostKey.trimmingCharacters(in: .whitespacesAndNewlines),
                    useKnownHosts: true
                )
            } else {
                sshMeta = nil
            }

            let saved = try companionStore.savePairedCompanion(
                from: draft,
                customName: pairingNameDraft,
                sshTunnel: sshMeta,
                sshPassword: needsSsh && sshAuthMethod == .password ? sshPassword : nil,
                sshPrivateKeyPem: needsSsh && sshAuthMethod == .privateKey ? sshPrivateKeyPem : nil,
                sshKeyPassphrase: needsSsh && sshAuthMethod == .privateKey ? sshKeyPassphrase : nil
            )
            showPairManualSheet = false
            resetPairingDraftFields()
            Task { await companionStore.connect(companionId: saved.id) }
        } catch {
            pairError = error.localizedDescription
        }
    }

    private func resetPairingDraftFields() {
        manualPairUri = ""
        pairingNameDraft = ""
        pairError = nil
        sshJumpHost = ""
        sshJumpPortText = "22"
        sshUsername = ""
        sshAuthMethod = .privateKey
        sshPrivateKeyPem = ""
        sshKeyPassphrase = ""
        sshPassword = ""
        sshPinnedHostKey = ""
    }

    private var statusDotColor: Color {
        switch companionStore.connectionState {
        case .connected: return VersyxTheme.liveGreen
        case .connecting: return VersyxTheme.warningAmber
        case .vaultLocked: return VersyxTheme.warningAmber
        case .failed: return VersyxTheme.errorRed
        case .disconnected: return Color(uiColor: .systemGray3)
        }
    }
}
