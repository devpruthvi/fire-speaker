package io.github.nvpr.firespeaker

import android.app.Service
import android.content.Intent
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log
import io.github.nvpr.firespeaker.audio.AudioOutput
import io.github.nvpr.firespeaker.core.audio.ToneSource
import io.github.nvpr.firespeaker.platform.Foreground

/** Hosts the receiver. */
class SpeakerService : Service() {
    private val handler = Handler(Looper.getMainLooper())
    private var toneOutput: AudioOutput? = null
    private lateinit var foreground: Foreground

    override fun onCreate() {
        super.onCreate()
        foreground = Foreground(this)
        foreground.update(playing = false, text = getString(R.string.status_idle))
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_TEST_TONE) {
            playTestTone(intent.getIntExtra(EXTRA_TONE_MS, DEFAULT_TONE_MS).coerceIn(100, 60_000))
        }
        return START_STICKY
    }

    override fun onDestroy() {
        toneOutput?.release()
        toneOutput = null
        super.onDestroy()
    }

    private fun playTestTone(durationMs: Int) {
        if (toneOutput != null) return
        Log.i(TAG, "playing test tone")
        val tone = ToneSource(durationMs = durationMs)
        foreground.update(playing = true, text = getString(R.string.test_tone))
        val output = AudioOutput(tone).also { toneOutput = it }
        output.start()
        handler.postDelayed({
            Log.i(TAG, "test tone done, pipeline latency %.1f ms".format(output.pipelineLatencyMs()))
            output.release()
            toneOutput = null
            foreground.update(playing = false, text = getString(R.string.status_idle))
        }, durationMs + 300L)
    }

    companion object {
        private const val TAG = "SpeakerService"
        const val ACTION_TEST_TONE = "io.github.nvpr.firespeaker.action.TEST_TONE"
        const val EXTRA_TONE_MS = "tone_ms"
        const val DEFAULT_TONE_MS = 2000
    }
}
