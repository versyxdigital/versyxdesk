import SwiftUI
import VersyxDeskLogic

/// Full-screen monochrome `#060606` Security Vault Lock overlay (Face ID / Touch ID unlock gate)
/// and opaque App Switcher privacy veil protecting saved targets and credentials.
struct VaultLockOverlayView: View {
    @ObservedObject var vault: VaultCoordinator
    let showUnlockPrompt: Bool
    @EnvironmentObject private var l10n: LocalizationStore

    var body: some View {
        ZStack {
            VersyxTheme.stage.ignoresSafeArea()

            VStack(spacing: 18) {
                Image(systemName: iconName)
                    .font(.system(size: 36, weight: .light))
                    .foregroundStyle(VersyxTheme.textPrimary)

                VStack(spacing: 6) {
                    Text("VersyxDesk")
                        .font(VersyxTheme.ui(22, weight: .semibold))
                        .foregroundStyle(VersyxTheme.textPrimary)
                    Text(
                        showUnlockPrompt
                            ? l10n.tr(.vaultOverlayLocked, fallback: "VersyxDesk Locked")
                            : l10n.tr(.vaultOverlayProtected, fallback: "Protected")
                    )
                        .font(VersyxTheme.mono(12, weight: .regular))
                        .foregroundStyle(VersyxTheme.textMuted)
                }

                if showUnlockPrompt {
                    if let err = vault.lastAuthError {
                        Text(err)
                            .font(VersyxTheme.ui(12, weight: .regular))
                            .foregroundStyle(VersyxTheme.errorRed)
                            .multilineTextAlignment(.center)
                            .padding(.horizontal, 24)
                    }

                    Button {
                        Task { await vault.unlock() }
                    } label: {
                        Label(
                            l10n.trFmt(
                                .vaultUnlockWithName,
                                fallback: "Unlock with {biometry}",
                                args: [("biometry", vault.availableBiometry.displayName)]
                            ),
                            systemImage: iconName
                        )
                            .frame(minWidth: 220)
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.large)
                    .padding(.top, 6)
                }
            }
            .padding(28)
        }
    }

    private var iconName: String {
        switch vault.availableBiometry {
        case .faceID: return "faceid"
        case .touchID: return "touchid"
        case .opticID: return "opticid"
        case .none: return "lock.shield"
        }
    }
}
