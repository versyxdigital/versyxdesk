package digital.versyx.versyxdesk.notifications

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import digital.versyx.versyxdesk.MainActivity
import digital.versyx.versyxdesk.R
import digital.versyx.versyxdesk.core.L10n

/**
 * Manages privacy-safe local Android notifications for Mobile AI Co-Pilot Companion Bridge
 * events (pending Approval Gates and Region Watcher Alerts).
 * - Uses strictly `VISIBILITY_PRIVATE` so sensitive desktop text, typed secrets, or OCR snippets
 *   are NEVER leaked on the lock screen.
 * - `POST_NOTIFICATIONS` is checked at runtime (API 33+) and never requested until the user pairs
 *   a Companion Bridge.
 */
class CompanionNotificationManager(private val context: Context) {

    fun ensureChannelsCreated() {
        val mgr = context.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager ?: return
        val approvalsChannel = NotificationChannel(
            CHANNEL_APPROVALS,
            "Co-Pilot Approvals",
            NotificationManager.IMPORTANCE_HIGH,
        ).apply {
            description = "Alerts when an AI Co-Pilot action awaits approval on your desktop."
            lockscreenVisibility = NotificationCompat.VISIBILITY_PRIVATE
        }
        val watchersChannel = NotificationChannel(
            CHANNEL_WATCHERS,
            "Region Watcher Alerts",
            NotificationManager.IMPORTANCE_DEFAULT,
        ).apply {
            description = "Alerts triggered by Region Watchers on monitored remote desktops."
            lockscreenVisibility = NotificationCompat.VISIBILITY_PRIVATE
        }
        mgr.createNotificationChannel(approvalsChannel)
        mgr.createNotificationChannel(watchersChannel)
    }

    fun hasNotificationPermission(): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return true
        return ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.POST_NOTIFICATIONS,
        ) == PackageManager.PERMISSION_GRANTED
    }

    /** Posts a redacted approval alert; never puts raw action parameters or secrets into body text. */
    fun notifyPendingApproval(hostName: String, pendingCount: Int) {
        if (!hasNotificationPermission()) return
        ensureChannelsCreated()
        val title = L10n.tr("mobile.companion.notif_approval_title", "Co-Pilot approval needed")
        val body = "$hostName · $pendingCount action(s) awaiting review"
        val publicTitle = "VersyxDesk Co-Pilot"
        val publicBody = "Approval requested"

        val publicVersion = NotificationCompat.Builder(context, CHANNEL_APPROVALS)
            .setSmallIcon(R.drawable.ic_launcher_foreground)
            .setContentTitle(publicTitle)
            .setContentText(publicBody)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .build()

        val notification = NotificationCompat.Builder(context, CHANNEL_APPROVALS)
            .setSmallIcon(R.drawable.ic_launcher_foreground)
            .setContentTitle(title)
            .setContentText(body)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setCategory(NotificationCompat.CATEGORY_STATUS)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setPublicVersion(publicVersion)
            .setAutoCancel(true)
            .setContentIntent(createOpenCompanionPendingIntent())
            .build()

        runCatching {
            NotificationManagerCompat.from(context).notify(NOTIF_ID_APPROVAL, notification)
        }
    }

    /** Posts a redacted Region Watcher trigger alert (strictly omits raw OCR text from notification). */
    fun notifyWatcherAlert(hostName: String, watcherName: String) {
        if (!hasNotificationPermission()) return
        ensureChannelsCreated()
        val title = L10n.tr("mobile.companion.notif_watcher_title", "Region Watcher triggered")
        val safeWatcher = watcherName.take(60)
        val body = "$hostName · $safeWatcher"

        val publicVersion = NotificationCompat.Builder(context, CHANNEL_WATCHERS)
            .setSmallIcon(R.drawable.ic_launcher_foreground)
            .setContentTitle("VersyxDesk")
            .setContentText("Region Watcher triggered")
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .build()

        val notification = NotificationCompat.Builder(context, CHANNEL_WATCHERS)
            .setSmallIcon(R.drawable.ic_launcher_foreground)
            .setContentTitle(title)
            .setContentText(body)
            .setPriority(NotificationCompat.PRIORITY_DEFAULT)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setPublicVersion(publicVersion)
            .setAutoCancel(true)
            .setContentIntent(createOpenCompanionPendingIntent())
            .build()

        runCatching {
            NotificationManagerCompat.from(context).notify(NOTIF_ID_WATCHER, notification)
        }
    }

    fun cancelAll() {
        runCatching { NotificationManagerCompat.from(context).cancelAll() }
    }

    private fun createOpenCompanionPendingIntent(): PendingIntent {
        val intent = Intent(context, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            putExtra(EXTRA_OPEN_COMPANION_TAB, true)
        }
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        return PendingIntent.getActivity(context, REQUEST_CODE_OPEN_COMPANION, intent, flags)
    }

    companion object {
        const val CHANNEL_APPROVALS = "versyx_companion_approvals"
        const val CHANNEL_WATCHERS = "versyx_companion_watchers"
        const val EXTRA_OPEN_COMPANION_TAB = "digital.versyx.versyxdesk.OPEN_COMPANION_TAB"
        private const val REQUEST_CODE_OPEN_COMPANION = 4686
        private const val NOTIF_ID_APPROVAL = 46861
        private const val NOTIF_ID_WATCHER = 46862
    }
}
