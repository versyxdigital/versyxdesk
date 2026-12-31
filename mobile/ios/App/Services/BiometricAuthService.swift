import Foundation
import LocalAuthentication
import VersyxDeskLogic

/// Face ID / Touch ID / Optic ID authentication service using `LocalAuthentication.LAContext`.
/// Uses `.deviceOwnerAuthentication` directly when `allowPasscodeFallback == true` so Apple's
/// unified biometric + device passcode sheet works seamlessly without `LAError.userFallback` errors.
final class BiometricAuthService: BiometricAuthProtocol, @unchecked Sendable {
    func availableBiometry() -> BiometryKind {
        let context = LAContext()
        var error: NSError?
        _ = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error)
        switch context.biometryType {
        case .faceID: return .faceID
        case .touchID: return .touchID
        case .opticID: return .opticID
        default: return .none
        }
    }

    func authenticate(reason: String, allowPasscodeFallback: Bool) async throws {
        let context = LAContext()
        context.localizedCancelTitle = L10n.shared.common(.cancel, fallback: "Cancel")

        let policy: LAPolicy = allowPasscodeFallback
            ? .deviceOwnerAuthentication
            : .deviceOwnerAuthenticationWithBiometrics

        var error: NSError?
        guard context.canEvaluatePolicy(policy, error: &error) else {
            throw VaultError.biometricUnavailable(
                error?.localizedDescription ?? "Device authentication is not configured on this device."
            )
        }

        do {
            let success = try await context.evaluatePolicy(policy, localizedReason: reason)
            if !success {
                throw VaultError.biometricFailed("Authentication did not succeed.")
            }
        } catch let laError as LAError {
            throw Self.mapLAError(laError)
        } catch {
            throw VaultError.biometricFailed(error.localizedDescription)
        }
    }

    private static func mapLAError(_ laError: LAError) -> VaultError {
        switch laError.code {
        case .userCancel, .appCancel, .systemCancel:
            return .biometricCancelled
        case .biometryLockout, .biometryNotAvailable, .biometryNotEnrolled, .passcodeNotSet:
            return .biometricUnavailable(laError.localizedDescription)
        default:
            return .biometricFailed(laError.localizedDescription)
        }
    }
}
