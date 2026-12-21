package io.github.nvpr.firespeaker.platform

import android.content.Context
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Build
import android.provider.Settings

/**
 * Describes the TV device the receiver runs on. Everything device-specific
 * (Fire OS, Google TV, other Android TV boxes) is detected here, so the rest of
 * the app stays generic.
 */
data class DeviceInfo(
    /** User-visible name, such as "Living Room Fire TV" or "onn 4K Pro". */
    val name: String,
    val manufacturer: String,
    val model: String,
    val platform: Platform,
    val sdkInt: Int,
    /** Built-in speaker, as on the Fire TV Cube; null on boxes without one. */
    val builtInSpeaker: AudioDeviceInfo?,
) {
    enum class Platform(val id: String) {
        FIRE_OS("fireos"),
        GOOGLE_TV("googletv"),
        ANDROID_TV("androidtv"),
    }

    companion object {
        fun detect(context: Context): DeviceInfo {
            val pm = context.packageManager
            val platform = when {
                pm.hasSystemFeature("amazon.hardware.fire_tv") ||
                    Build.MANUFACTURER.equals("Amazon", ignoreCase = true) -> Platform.FIRE_OS
                pm.hasSystemFeature("com.google.android.feature.GOOGLE_EXPERIENCE") -> Platform.GOOGLE_TV
                else -> Platform.ANDROID_TV
            }
            val name = listOf(
                Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME),
                Settings.Secure.getString(context.contentResolver, "bluetooth_name"),
            ).firstOrNull { !it.isNullOrBlank() } ?: "${Build.MANUFACTURER} ${Build.MODEL}"
            val speaker = context.getSystemService(AudioManager::class.java)
                .getDevices(AudioManager.GET_DEVICES_OUTPUTS)
                .firstOrNull { it.type == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER }
            return DeviceInfo(name.trim(), Build.MANUFACTURER, Build.MODEL, platform, Build.VERSION.SDK_INT, speaker)
        }
    }
}
