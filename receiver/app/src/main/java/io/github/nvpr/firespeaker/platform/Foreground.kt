package io.github.nvpr.firespeaker.platform

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.util.Log
import io.github.nvpr.firespeaker.MainActivity
import io.github.nvpr.firespeaker.R

/**
 * Keeps the speaker service in the foreground across Android versions.
 *
 * - Android 9 (Fire OS 7) has no service types.
 * - Android 10+: `connectedDevice` while waiting for a sender, plus
 *   `mediaPlayback` while playing.
 * - Android 15 forbids starting a `mediaPlayback` service from BOOT_COMPLETED,
 *   which is why the waiting state uses `connectedDevice`.
 */
class Foreground(private val service: Service) {
    private val notifications = service.getSystemService(NotificationManager::class.java)
    private var playing: Boolean? = null
    private var text: String? = null

    init {
        notifications.createNotificationChannel(
            NotificationChannel(CHANNEL, service.getString(R.string.channel_name), NotificationManager.IMPORTANCE_LOW),
        )
    }

    /** Enters or updates the foreground state. Safe to call often. */
    fun update(playing: Boolean, text: String) {
        if (playing == this.playing && text == this.text) return
        val notification = build(text)
        if (playing != this.playing) {
            startForeground(notification, playing)
        } else {
            notifications.notify(ID, notification)
        }
        this.playing = playing
        this.text = text
    }

    private fun startForeground(notification: Notification, playing: Boolean) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            service.startForeground(ID, notification)
            return
        }
        val waiting = ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
        val type = if (playing) waiting or ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK else waiting
        try {
            service.startForeground(ID, notification, type)
        } catch (e: RuntimeException) {
            // Some versions refuse a type change from the background; keep the old one.
            Log.w(TAG, "foreground type change refused, keeping connectedDevice", e)
            service.startForeground(ID, notification, waiting)
        }
    }

    private fun build(text: String): Notification {
        val open = PendingIntent.getActivity(
            service, 0, Intent(service, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        return Notification.Builder(service, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(service.getString(R.string.app_name))
            .setContentText(text)
            .setContentIntent(open)
            .setOngoing(true)
            .setShowWhen(false)
            .setCategory(Notification.CATEGORY_SERVICE)
            .build()
    }

    companion object {
        private const val TAG = "Foreground"
        private const val CHANNEL = "speaker"
        private const val ID = 1

        /** Starts [service] as a foreground service; allowed from the background too. */
        fun start(context: Context, service: Intent) {
            context.startForegroundService(service)
        }
    }
}
