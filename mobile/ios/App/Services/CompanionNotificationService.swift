import Foundation
import UserNotifications
import VersyxDeskLogic

/// Manages privacy-preserving local notifications for AI Co-Pilot Companion pending approvals
/// and Region Watcher alerts. Bodies are strictly redacted (zero sensitive desktop text,
/// credentials, or private URLs appear on the iOS Lock Screen).
final class CompanionNotificationService: NSObject, UNUserNotificationCenterDelegate, @unchecked Sendable {
    static let categoryApproval = "VERSYX_COMPANION_APPROVAL"
    static let categoryWatcher = "VERSYX_COMPANION_WATCHER"

    private let center: UNUserNotificationCenter
    var onNotificationTapped: (@MainActor () -> Void)?

    init(center: UNUserNotificationCenter = .current()) {
        self.center = center
        super.init()
    }

    func configureCategories() {
        let approvalCat = UNNotificationCategory(
            identifier: Self.categoryApproval,
            actions: [],
            intentIdentifiers: [],
            options: [.customDismissAction]
        )
        let watcherCat = UNNotificationCategory(
            identifier: Self.categoryWatcher,
            actions: [],
            intentIdentifiers: [],
            options: []
        )
        center.setNotificationCategories([approvalCat, watcherCat])
        center.delegate = self
    }

    func requestAuthorizationIfNeeded() async -> Bool {
        let settings = await center.notificationSettings()
        switch settings.authorizationStatus {
        case .authorized, .provisional, .ephemeral:
            return true
        case .notDetermined:
            return (try? await center.requestAuthorization(options: [.alert, .sound, .badge])) ?? false
        case .denied:
            return false
        @unknown default:
            return false
        }
    }

    /// Formats strictly redacted notification content safe for the iOS Lock Screen:
    /// generic localized title + generic prompt with ZERO hostnames, watcher names,
    /// desktop text, user prompts, URLs, or secrets.
    static func redactedApprovalContent(
        title: String,
        hostName _: String
    ) -> (title: String, body: String) {
        let cleanTitle = sanitizeTitle(title, fallback: "AI Approval Required")
        return (title: cleanTitle, body: "Open VersyxDesk to review the pending agent action.")
    }

    static func redactedWatcherContent(
        title: String,
        watcherName _: String?,
        hostName _: String?
    ) -> (title: String, body: String) {
        let cleanTitle = sanitizeTitle(title, fallback: "Region Watcher Alert")
        return (title: cleanTitle, body: "Open VersyxDesk to view the triggered screen watcher.")
    }

    func postApprovalAlert(approval: CompanionApprovalDTO, title: String) {
        let formatted = Self.redactedApprovalContent(title: title, hostName: approval.hostName)
        let content = UNMutableNotificationContent()
        content.title = formatted.title
        content.body = formatted.body
        content.sound = .default
        content.categoryIdentifier = Self.categoryApproval
        content.userInfo = ["kind": "approval", "sessionId": approval.sessionId]

        let req = UNNotificationRequest(
            identifier: "approval.\(approval.id)",
            content: content,
            trigger: nil
        )
        center.add(req, withCompletionHandler: nil)
    }

    func postWatcherAlert(alert: CompanionWatcherAlertDTO, title: String) {
        let formatted = Self.redactedWatcherContent(
            title: title,
            watcherName: alert.watcherName,
            hostName: alert.hostName
        )
        let content = UNMutableNotificationContent()
        content.title = formatted.title
        content.body = formatted.body
        content.sound = .default
        content.categoryIdentifier = Self.categoryWatcher
        content.userInfo = ["kind": "watcher", "sessionId": alert.sessionId]

        let req = UNNotificationRequest(
            identifier: "watcher.\(alert.id)",
            content: content,
            trigger: nil
        )
        center.add(req, withCompletionHandler: nil)
    }

    func clearDeliveredNotifications() {
        center.removeAllDeliveredNotifications()
    }

    // MARK: - UNUserNotificationCenterDelegate

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        [.banner, .sound]
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse
    ) async {
        if let handler = onNotificationTapped {
            await handler()
        }
    }

    private static func sanitizeTitle(_ raw: String, fallback: String) -> String {
        let cleaned = raw
            .replacingOccurrences(of: "\r", with: " ")
            .replacingOccurrences(of: "\n", with: " ")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleaned.isEmpty else { return fallback }
        return String(cleaned.prefix(64))
    }
}
