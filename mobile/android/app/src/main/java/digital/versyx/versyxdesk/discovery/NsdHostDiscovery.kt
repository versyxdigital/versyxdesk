package digital.versyx.versyxdesk.discovery

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import digital.versyx.versyxdesk.core.DiscoveredTarget
import digital.versyx.versyxdesk.core.DiscoveryKind
import digital.versyx.versyxdesk.core.MobileCoreBridge
import digital.versyx.versyxdesk.core.isTailscaleCgnatIp
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.launch
import java.net.Inet4Address
import java.net.NetworkInterface
import java.util.ArrayDeque
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

data class LocalTailscaleStatus(
    val active: Boolean,
    val localIp: String? = null,
)

/**
 * Combines Android native `NsdManager` (`_versyxdesk._tcp.`) browsing (acquiring a Wi-Fi
 * `MulticastLock` strictly for the active scan lifecycle, cleanly unregistering all API 34+
 * callbacks, and serializing pre-API-34 `resolveService` calls) with `versyxdesk-mobile-core`'s
 * mDNS scanner and local Tailscale `100.64.0.0/10` interface detection.
 */
class NsdHostDiscovery(
    private val context: Context,
    private val coreBridge: MobileCoreBridge,
) {
    fun detectLocalTailscale(): LocalTailscaleStatus {
        return runCatching {
            val interfaces = NetworkInterface.getNetworkInterfaces() ?: return LocalTailscaleStatus(false)
            while (interfaces.hasMoreElements()) {
                val iface = interfaces.nextElement()
                if (!iface.isUp || iface.isLoopback) continue
                val addrs = iface.inetAddresses
                while (addrs.hasMoreElements()) {
                    val addr = addrs.nextElement()
                    if (addr is Inet4Address) {
                        val ip = addr.hostAddress ?: continue
                        if (isTailscaleCgnatIp(ip)) {
                            return LocalTailscaleStatus(active = true, localIp = ip)
                        }
                    }
                }
            }
            LocalTailscaleStatus(false)
        }.getOrDefault(LocalTailscaleStatus(false))
    }

    fun observeLanHosts(): Flow<List<DiscoveredTarget>> = callbackFlow {
        val discovered = ConcurrentHashMap<String, DiscoveredTarget>()
        val closed = AtomicBoolean(false)
        val nsdManager = context.getSystemService(Context.NSD_SERVICE) as? NsdManager
        val wifiManager = context.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
        val multicastLock = runCatching {
            wifiManager?.createMulticastLock("versyxdesk_lan_discovery")?.apply {
                setReferenceCounted(false)
                acquire()
            }
        }.getOrNull()
        val resolveExecutor = Executors.newSingleThreadExecutor()

        // Track active API 34+ ServiceInfoCallbacks so every registration is cleanly unregistered on close.
        val activeApi34Callbacks = ConcurrentHashMap.newKeySet<Any>()
        // Serialize legacy (< API 34) resolveService() calls to avoid FAILURE_ALREADY_ACTIVE.
        val legacyResolveLock = Any()
        val legacyQueue = ArrayDeque<NsdServiceInfo>()
        var legacyResolving = false

        fun publish() {
            if (!closed.get()) {
                trySend(discovered.values.sortedBy { it.name.lowercase() })
            }
        }

        @Suppress("DEPRECATION")
        fun drainLegacyQueue() {
            val manager = nsdManager ?: return
            val next = synchronized(legacyResolveLock) {
                if (closed.get() || legacyResolving || legacyQueue.isEmpty()) {
                    return
                }
                legacyResolving = true
                legacyQueue.removeFirst()
            }
            val started = runCatching {
                manager.resolveService(
                    next,
                    object : NsdManager.ResolveListener {
                        override fun onResolveFailed(info: NsdServiceInfo, errorCode: Int) {
                            synchronized(legacyResolveLock) { legacyResolving = false }
                            drainLegacyQueue()
                        }

                        override fun onServiceResolved(resolved: NsdServiceInfo) {
                            val ip = resolved.host?.hostAddress
                            if (ip != null && !closed.get()) {
                                val target = serviceInfoToTarget(resolved, ip)
                                discovered["${target.ip}:${target.port}"] = target
                                publish()
                            }
                            synchronized(legacyResolveLock) { legacyResolving = false }
                            drainLegacyQueue()
                        }
                    },
                )
            }.isSuccess
            if (!started) {
                synchronized(legacyResolveLock) { legacyResolving = false }
                drainLegacyQueue()
            }
        }

        fun resolveService(serviceInfo: NsdServiceInfo) {
            val manager = nsdManager ?: return
            if (closed.get()) return
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                val callback = object : NsdManager.ServiceInfoCallback {
                    override fun onServiceInfoCallbackRegistrationFailed(errorCode: Int) {
                        activeApi34Callbacks.remove(this)
                    }

                    override fun onServiceUpdated(updated: NsdServiceInfo) {
                        val ip = updated.hostAddresses
                            .firstOrNull { it is Inet4Address }
                            ?.hostAddress
                            ?: updated.hostAddresses.firstOrNull()?.hostAddress
                        if (ip != null && !closed.get()) {
                            val target = serviceInfoToTarget(updated, ip)
                            discovered["${target.ip}:${target.port}"] = target
                            publish()
                        }
                        if (activeApi34Callbacks.remove(this)) {
                            runCatching { manager.unregisterServiceInfoCallback(this) }
                        }
                    }

                    override fun onServiceLost() {}
                    override fun onServiceInfoCallbackUnregistered() {
                        activeApi34Callbacks.remove(this)
                    }
                }
                activeApi34Callbacks.add(callback)
                val ok = runCatching {
                    manager.registerServiceInfoCallback(serviceInfo, resolveExecutor, callback)
                }.isSuccess
                if (!ok) {
                    activeApi34Callbacks.remove(callback)
                }
            } else {
                synchronized(legacyResolveLock) {
                    legacyQueue.addLast(serviceInfo)
                }
                drainLegacyQueue()
            }
        }

        val coreJob = launch {
            runCatching { coreBridge.discoverNearbyHosts(timeoutMs = 1500L) }
                .getOrDefault(emptyList())
                .forEach { host ->
                    discovered["${host.ip}:${host.port}"] = host
                }
            publish()
        }

        val discoveryListener = object : NsdManager.DiscoveryListener {
            override fun onDiscoveryStarted(regType: String) {}

            override fun onServiceFound(serviceInfo: NsdServiceInfo) {
                if (!serviceInfo.serviceType.contains("_versyxdesk")) return
                resolveService(serviceInfo)
            }

            override fun onServiceLost(serviceInfo: NsdServiceInfo) {
                val removed = discovered.entries.removeIf { it.value.name == serviceInfo.serviceName }
                if (removed) publish()
            }

            override fun onDiscoveryStopped(serviceType: String) {}
            override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) {}
            override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) {}
        }

        var discoveryStarted = false
        if (nsdManager != null) {
            runCatching {
                nsdManager.discoverServices(
                    SERVICE_TYPE,
                    NsdManager.PROTOCOL_DNS_SD,
                    discoveryListener,
                )
                discoveryStarted = true
            }
        }

        awaitClose {
            closed.set(true)
            coreJob.cancel()
            synchronized(legacyResolveLock) {
                legacyQueue.clear()
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE && nsdManager != null) {
                val pending = activeApi34Callbacks.toList()
                activeApi34Callbacks.clear()
                pending.forEach { cb ->
                    runCatching {
                        nsdManager.unregisterServiceInfoCallback(cb as NsdManager.ServiceInfoCallback)
                    }
                }
            }
            if (discoveryStarted && nsdManager != null) {
                runCatching { nsdManager.stopServiceDiscovery(discoveryListener) }
            }
            resolveExecutor.shutdownNow()
            runCatching {
                if (multicastLock?.isHeld == true) {
                    multicastLock.release()
                }
            }
        }
    }

    private fun serviceInfoToTarget(info: NsdServiceInfo, ip: String): DiscoveredTarget {
        val attrs = info.attributes
        val ver = attrs["ver"]?.toString(Charsets.UTF_8)
        val fp = attrs["fp"]?.toString(Charsets.UTF_8)
        val quic = attrs["quic"]?.toString(Charsets.UTF_8)?.let { it == "1" || it.equals("true", true) } ?: true
        val port = if (info.port in 1..65535) info.port else 4685
        return DiscoveredTarget(
            source = if (isTailscaleCgnatIp(ip)) DiscoveryKind.TAILSCALE else DiscoveryKind.LAN,
            name = info.serviceName.ifBlank { ip },
            hostname = ip,
            ip = ip,
            port = port,
            hostVersion = ver,
            certFpPrefix = fp,
            quicEnabled = quic,
            online = true,
            hostReady = true,
        )
    }

    companion object {
        const val SERVICE_TYPE = "_versyxdesk._tcp."
    }
}
