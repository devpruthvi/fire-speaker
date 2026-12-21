package io.github.nvpr.firespeaker

import android.app.Service
import android.content.Intent
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log
import io.github.nvpr.firespeaker.platform.DeviceInfo
import io.github.nvpr.firespeaker.platform.Foreground

/** Foreground service hosting the [Speaker]. */
class SpeakerService : Service() {
    private val main = Handler(Looper.getMainLooper())
    private lateinit var foreground: Foreground
    lateinit var settings: Settings
        private set
    lateinit var device: DeviceInfo
        private set
    var speaker: Speaker? = null
        private set

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        foreground = Foreground(this)
        foreground.update(playing = false, text = getString(R.string.status_idle))
        settings = Settings(this)
        device = DeviceInfo.detect(this)
        Log.i(TAG, "device: $device")
        speaker = try {
            Speaker(settings, device) { status -> main.post { onStatus(status) } }.also { it.start() }
        } catch (e: Exception) {
            Log.e(TAG, "cannot start the receiver", e)
            null
        }
        instance = this
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_TEST_TONE ->
                speaker?.playTestTone(intent.getIntExtra(EXTRA_TONE_MS, DEFAULT_TONE_MS).coerceIn(100, 60_000))
        }
        return START_STICKY
    }

    override fun onDestroy() {
        instance = null
        speaker?.stop()
        super.onDestroy()
    }

    private fun onStatus(status: Speaker.Status) {
        val text = when {
            status.sender != null -> getString(R.string.status_playing, status.sender)
            status.toneActive -> getString(R.string.test_tone)
            else -> getString(R.string.status_idle)
        }
        foreground.update(playing = status.playing || status.toneActive, text = text)
    }

    companion object {
        private const val TAG = "SpeakerService"
        const val ACTION_TEST_TONE = "io.github.nvpr.firespeaker.action.TEST_TONE"
        const val EXTRA_TONE_MS = "tone_ms"
        const val DEFAULT_TONE_MS = 2000

        /** The running service, for the status screen in the same process. */
        @Volatile var instance: SpeakerService? = null
            private set
    }
}
