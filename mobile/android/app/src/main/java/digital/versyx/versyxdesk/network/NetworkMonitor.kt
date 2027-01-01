package digital.versyx.versyxdesk.network

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Handler
import android.os.Looper
import java.io.Closeable
import java.util.concurrent.atomic.AtomicBoolean

data class NetworkSnapshot(
    val connected: Boolean = true,
    val onCellular: Boolean = false,
    val onWifi: Boolean = false,
    val onVpn: Boolean = false,
)

/**
 * Watches Android network transitions (Wi-Fi <-> 5G / LTE / Tailscale VPN handoffs) via
 * `ConnectivityManager.NetworkCallback` and invokes [onNetworkChanged] with a 350 ms debounce so
 * `MobileDesktopSession.setNetworkChanged()` wakes reconnect backoff or requests a fresh IDR frame.
 */
class NetworkMonitor(
    context: Context,
    private val debounceMs: Long = 350L,
    private val onNetworkChanged: (NetworkSnapshot) -> Unit,
) : Closeable {

    private val connectivityManager =
        context.applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
    private val handler = Handler(Looper.getMainLooper())
    private val lock = Any()
    private val closed = AtomicBoolean(false)

    private var registered = false
    private var lastSignature: String? = null
    private var pendingNotify: Runnable? = null

    private val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            scheduleEvaluation()
        }

        override fun onLost(network: Network) {
            scheduleEvaluation()
        }

        override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
            scheduleEvaluation()
        }
    }

    fun start() {
        val cm = connectivityManager ?: return
        synchronized(lock) {
            if (closed.get() || registered) return
            val initial = readSnapshot(cm)
            lastSignature = signatureOf(initial)
            val request = NetworkRequest.Builder()
                .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                .build()
            runCatching {
                cm.registerNetworkCallback(request, callback)
                registered = true
            }
        }
    }

    fun currentSnapshot(): NetworkSnapshot {
        val cm = connectivityManager ?: return NetworkSnapshot()
        return readSnapshot(cm)
    }

    private fun scheduleEvaluation() {
        if (closed.get()) return
        val runnable = Runnable {
            if (closed.get()) return@Runnable
            val cm = connectivityManager ?: return@Runnable
            val snap = readSnapshot(cm)
            val sig = signatureOf(snap)
            val changed = synchronized(lock) {
                if (closed.get() || sig == lastSignature) {
                    false
                } else {
                    lastSignature = sig
                    true
                }
            }
            if (changed) {
                onNetworkChanged(snap)
            }
        }
        synchronized(lock) {
            if (closed.get()) return
            pendingNotify?.let { handler.removeCallbacks(it) }
            pendingNotify = runnable
            handler.postDelayed(runnable, debounceMs)
        }
    }

    private fun readSnapshot(cm: ConnectivityManager): NetworkSnapshot {
        val active = cm.activeNetwork ?: return NetworkSnapshot(connected = false)
        val caps = cm.getNetworkCapabilities(active) ?: return NetworkSnapshot(connected = false)
        val hasInternet = caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
        val onWifi = caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
        val onCellular = caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)
        val onVpn = caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
        return NetworkSnapshot(
            connected = hasInternet,
            onCellular = onCellular && !onWifi,
            onWifi = onWifi,
            onVpn = onVpn,
        )
    }

    private fun signatureOf(s: NetworkSnapshot): String =
        "${s.connected}:${s.onWifi}:${s.onCellular}:${s.onVpn}"

    override fun close() {
        if (!closed.compareAndSet(false, true)) return
        val wasRegistered: Boolean
        synchronized(lock) {
            pendingNotify?.let { handler.removeCallbacks(it) }
            pendingNotify = null
            wasRegistered = registered
            registered = false
        }
        if (wasRegistered) {
            runCatching { connectivityManager?.unregisterNetworkCallback(callback) }
        }
    }
}
