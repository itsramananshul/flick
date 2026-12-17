package dev.flick.android.link

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import java.util.concurrent.Executors
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * Flick desktops on this Wi-Fi, from Bonjour (_flick-link._tcp) through
 * NsdManager. A found address is a hint: pairing needs the code, and a paired
 * desktop must still show its pinned certificate.
 */
class LinkDiscovery(context: Context) {
    data class Found(val id: String, val name: String, val kind: String, val host: String, val port: Int)

    private val nsd = context.getSystemService(NsdManager::class.java)
    private val executor = Executors.newSingleThreadExecutor()
    private val mutableFound = MutableStateFlow<Map<String, Found>>(emptyMap())
    val found: StateFlow<Map<String, Found>> = mutableFound.asStateFlow()
    private var listener: NsdManager.DiscoveryListener? = null

    fun start() {
        if (listener != null || nsd == null) return
        val discovery = object : NsdManager.DiscoveryListener {
            override fun onDiscoveryStarted(serviceType: String) = Unit
            override fun onDiscoveryStopped(serviceType: String) = Unit
            override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) { listener = null }
            override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) = Unit
            override fun onServiceFound(serviceInfo: NsdServiceInfo) = resolve(serviceInfo)
            override fun onServiceLost(serviceInfo: NsdServiceInfo) {
                mutableFound.value = mutableFound.value.filterValues { it.name != serviceInfo.serviceName }
            }
        }
        listener = discovery
        runCatching { nsd.discoverServices(SERVICE_TYPE, NsdManager.PROTOCOL_DNS_SD, discovery) }
            .onFailure { listener = null }
    }

    fun stop() {
        listener?.let { runCatching { nsd?.stopServiceDiscovery(it) } }
        listener = null
    }

    @Suppress("DEPRECATION")
    private fun resolve(serviceInfo: NsdServiceInfo) {
        val manager = nsd ?: return
        val callback = object : NsdManager.ResolveListener {
            override fun onResolveFailed(serviceInfo: NsdServiceInfo, errorCode: Int) = Unit
            override fun onServiceResolved(resolved: NsdServiceInfo) {
                val attributes = resolved.attributes.mapValues { (_, value) -> value?.let { String(it) }.orEmpty() }
                val id = attributes["id"].orEmpty()
                val host = if (Build.VERSION.SDK_INT >= 34) {
                    resolved.hostAddresses.firstOrNull()?.hostAddress
                } else {
                    resolved.host?.hostAddress
                } ?: return
                if (!LinkCodes.isHex(id, 32) || attributes["v"] != "1" || !LinkRoute.privateAddress(host)) return
                val node = Found(
                    id = id,
                    name = attributes["n"].orEmpty().take(40).ifEmpty { resolved.serviceName },
                    kind = attributes["k"].orEmpty().take(10),
                    host = host,
                    port = resolved.port,
                )
                mutableFound.value = mutableFound.value + (id to node)
            }
        }
        if (Build.VERSION.SDK_INT >= 34) {
            runCatching { manager.resolveService(serviceInfo, executor, callback) }
        } else {
            runCatching { manager.resolveService(serviceInfo, callback) }
        }
    }

    companion object {
        const val SERVICE_TYPE = "_flick-link._tcp."
    }
}
