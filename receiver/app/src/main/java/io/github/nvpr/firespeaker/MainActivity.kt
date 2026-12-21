package io.github.nvpr.firespeaker

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.widget.Button
import android.widget.TextView
import io.github.nvpr.firespeaker.platform.DeviceInfo
import io.github.nvpr.firespeaker.platform.Foreground

/** D-pad-friendly status screen. */
class MainActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)
        val device = DeviceInfo.detect(this)
        findViewById<TextView>(R.id.status).text = getString(R.string.status_idle)
        findViewById<TextView>(R.id.version).text = getString(
            R.string.version_fmt,
            packageManager.getPackageInfo(packageName, 0).versionName,
            device.name,
            device.platform.id,
        )
        findViewById<Button>(R.id.test_tone).setOnClickListener { playTestTone() }
        handleIntent(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleIntent(intent)
    }

    /**
     * `adb shell am start -n <pkg>/.MainActivity --ez test_tone true [--ei tone_ms 10000]`
     * plays the test tone.
     */
    private fun handleIntent(intent: Intent?) {
        if (intent?.getBooleanExtra(EXTRA_TEST_TONE, false) == true) {
            playTestTone(intent.getIntExtra(SpeakerService.EXTRA_TONE_MS, SpeakerService.DEFAULT_TONE_MS))
        }
    }

    private fun playTestTone(durationMs: Int = SpeakerService.DEFAULT_TONE_MS) {
        Foreground.start(
            this,
            Intent(this, SpeakerService::class.java)
                .setAction(SpeakerService.ACTION_TEST_TONE)
                .putExtra(SpeakerService.EXTRA_TONE_MS, durationMs),
        )
    }

    companion object {
        const val EXTRA_TEST_TONE = "test_tone"
    }
}
