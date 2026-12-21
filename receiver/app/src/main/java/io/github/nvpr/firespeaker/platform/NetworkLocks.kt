package io.github.nvpr.firespeaker.platform

import android.annotation.SuppressLint
import android.content.Context
import android.net.wifi.WifiManager
import android.os.Build
import android.util.Log

/**
 * Wi-Fi power management can delay or drop packets while the TV is idle.
 * - The multicast lock lets mDNS queries through, so the receiver stays
 *   discoverable; held while the service runs.
 * - The Wi-Fi lock keeps the radio out of power save; held while playing.
 * Both are harmless on Ethernet.
 */
class NetworkLocks(context: Context) {
    private val wifi = context.applicationContext.getSystemService(WifiManager::class.java)
    private val multicast = wifi?.createMulticastLock(TAG)?.apply { setReferenceCounted(false) }

    @Suppress("DEPRECATION") // HIGH_PERF is deprecated on API 34+, but still the best lock with the screen off.
    private val highPerf = wifi?.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "$TAG:perf")
        ?.apply { setReferenceCounted(false) }

    // Android 10+: also ask for low latency (effective while the app is in the foreground).
    private val lowLatency = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        wifi?.createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "$TAG:lowlatency")?.apply { setReferenceCounted(false) }
    } else {
        null
    }

    fun holdMulticast(hold: Boolean) = set(multicast?.let { Lock({ it.acquire() }, { it.release() }, { it.isHeld }) }, hold)

    fun holdWifi(hold: Boolean) {
        set(highPerf?.let { Lock({ it.acquire() }, { it.release() }, { it.isHeld }) }, hold)
        set(lowLatency?.let { Lock({ it.acquire() }, { it.release() }, { it.isHeld }) }, hold)
    }

    fun releaseAll() {
        holdMulticast(false)
        holdWifi(false)
    }

    private class Lock(val acquire: () -> Unit, val release: () -> Unit, val held: () -> Boolean)

    @SuppressLint("WakelockTimeout")
    private fun set(lock: Lock?, hold: Boolean) {
        if (lock == null) return
        try {
            if (hold && !lock.held()) lock.acquire() else if (!hold && lock.held()) lock.release()
        } catch (e: RuntimeException) {
            Log.w(TAG, "lock change failed", e)
        }
    }

    private companion object {
        const val TAG = "FireSpeaker"
    }
}
