import SwiftUI
import VersyxDeskLogic

/// Owner-only two-step confirmation Remote Power sheet (`Lock`, `Sleep`, `Restart`).
struct RemotePowerSheet: View {
    @ObservedObject var viewModel: SessionViewModel
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var pendingAction: PowerActionKindModel?
    @State private var isExecuting: Bool = false

    var body: some View {
        NavigationStack {
            List {
                Section(l10n.trFmt(.sessionPowerControlsHost, fallback: "Host Power Controls ({host})", args: [("host", viewModel.host.name)])) {
                    powerRow(
                        action: .lock,
                        icon: "lock.fill",
                        subtitle: l10n.tr(.sessionPowerLockDesc, fallback: "Locks the Windows sign-in screen right away.")
                    )
                    powerRow(
                        action: .sleep,
                        icon: "moon.zzz.fill",
                        subtitle: l10n.tr(.sessionPowerSleepDesc, fallback: "Puts your PC to sleep. You can wake it later with Wake-on-LAN.")
                    )
                    powerRow(
                        action: .restart,
                        icon: "arrow.triangle.2.circlepath",
                        subtitle: l10n.tr(.sessionPowerRestartDesc, fallback: "Restarts your PC. Your connection will end while it restarts.")
                    )
                }
                .listRowBackground(VersyxTheme.surface)
            }
            .listStyle(.insetGrouped)
            .scrollContentBackground(.hidden)
            .background(VersyxTheme.stage)
            .navigationTitle(l10n.tr(.sessionPowerTitle, fallback: "Remote Power"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(l10n.common(.close, fallback: "Close")) { dismiss() }
                }
            }
        }
        .preferredColorScheme(.dark)
        .confirmationDialog(
            pendingAction.map { l10n.trFmt(.sessionPowerConfirmAction, fallback: "Confirm {action}?", args: [("action", $0.label)]) }
                ?? l10n.tr(.sessionPowerTitle, fallback: "Remote Power"),
            isPresented: Binding(get: { pendingAction != nil }, set: { if !$0 { pendingAction = nil } }),
            titleVisibility: .visible
        ) {
            if let action = pendingAction {
                Button(action.label, role: action == .restart ? .destructive : nil) {
                    isExecuting = true
                    Task {
                        _ = await viewModel.executeRemotePowerAction(action)
                        isExecuting = false
                        pendingAction = nil
                        dismiss()
                    }
                }
            }
            Button(l10n.common(.cancel, fallback: "Cancel"), role: .cancel) { pendingAction = nil }
        } message: {
            if let action = pendingAction {
                Text(confirmMessage(for: action))
            }
        }
        .onChange(of: vault.isLocked) { _, locked in
            if locked { dismiss() }
        }
        .overlay {
            if vault.isLocked || vault.isAppPrivacyVeilActive {
                VersyxTheme.stage.ignoresSafeArea()
            }
        }
    }

    private func confirmMessage(for action: PowerActionKindModel) -> String {
        switch action {
        case .lock:
            return l10n.trFmt(.sessionPowerConfirmLock, fallback: "This will lock {host}.", args: [("host", viewModel.host.name)])
        case .sleep:
            return l10n.trFmt(.sessionPowerConfirmSleep, fallback: "This will put {host} to sleep.", args: [("host", viewModel.host.name)])
        case .restart:
            return l10n.trFmt(.sessionPowerConfirmRestart, fallback: "This will restart {host}.", args: [("host", viewModel.host.name)])
        }
    }

    private func powerRow(action: PowerActionKindModel, icon: String, subtitle: String) -> some View {
        Button {
            pendingAction = action
        } label: {
            HStack(spacing: 12) {
                Image(systemName: icon)
                    .font(.system(size: 16))
                    .foregroundStyle(action == .restart ? VersyxTheme.errorRed : VersyxTheme.warningAmber)
                    .frame(width: 24)
                VStack(alignment: .leading, spacing: 2) {
                    Text(action.label)
                        .font(VersyxTheme.ui(14, weight: .semibold))
                        .foregroundStyle(VersyxTheme.textPrimary)
                    Text(subtitle)
                        .font(VersyxTheme.ui(12))
                        .foregroundStyle(VersyxTheme.textSecondary)
                }
                Spacer()
                if isExecuting && pendingAction == action {
                    ProgressView().tint(VersyxTheme.textPrimary)
                }
            }
        }
        .disabled(isExecuting)
    }
}
