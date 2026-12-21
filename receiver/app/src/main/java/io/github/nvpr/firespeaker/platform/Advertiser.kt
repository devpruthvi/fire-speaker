package io.github.nvpr.firespeaker.platform

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.util.Log
import io.github.nvpr.firespeaker.core.protocol.Protocol

/** Advertises the receiver as `_firespeaker._udp` over mDNS with NsdManager (no Play Services). */
class Advertiser(context: Context) {
    private val nsd = context.getSystemService(NsdManager::class.java)
    private var listener: NsdManager.RegistrationListener? = null

    @Volatile var registeredName: String? = null
        private set

    fun register(device: DeviceInfo, codecs: List<String>) {
        if (listener != null) return
        val info = NsdServiceInfo().apply {
            serviceName = device.name
            serviceType = Protocol.SERVICE_TYPE
            port = Protocol.CONTROL_PORT
            setAttribute("v", Protocol.VERSION.toString())
            setAttribute("media", Protocol.MEDIA_PORT.toString())
            setAttribute("codecs", codecs.joinToString(","))
            setAttribute("model", "${device.manufacturer} ${device.model}")
            setAttribute("platform", device.platform.id)
        }
        val l = object : NsdManager.RegistrationListener {
            override fun onServiceRegistered(info: NsdServiceInfo) {
                registeredName = info.serviceName
                Log.i(TAG, "advertised as \"${info.serviceName}\" (${Protocol.SERVICE_TYPE})")
            }

            override fun onRegistrationFailed(info: NsdServiceInfo, error: Int) {
                Log.e(TAG, "mDNS registration failed: $error")
                listener = null
            }

            override fun onServiceUnregistered(info: NsdServiceInfo) {
                registeredName = null
            }

            override fun onUnregistrationFailed(info: NsdServiceInfo, error: Int) {
                Log.w(TAG, "mDNS unregistration failed: $error")
            }
        }
        listener = l
        nsd.registerService(info, NsdManager.PROTOCOL_DNS_SD, l)
    }

    fun unregister() {
        val l = listener ?: return
        listener = null
        runCatching { nsd.unregisterService(l) }
    }

    private companion object {
        const val TAG = "Advertiser"
    }
}
