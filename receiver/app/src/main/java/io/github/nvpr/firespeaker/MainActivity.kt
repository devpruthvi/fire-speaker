package io.github.nvpr.firespeaker

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.View
import android.widget.Button
import android.widget.SeekBar
import android.widget.TextView
import io.github.nvpr.firespeaker.platform.DeviceInfo
import io.github.nvpr.firespeaker.platform.Foreground

/** D-pad-friendly status and settings screen. */
class MainActivity : Activity() {
    private val handler = Handler(Looper.getMainLooper())
    private lateinit var settings: Settings
    private lateinit var device: DeviceInfo
    private lateinit var status: TextView
    private lateinit var details: TextView
    private lateinit var volumeLabel: TextView
    private lateinit var latencyLabel: TextView
    private lateinit var output: Button

    private val refresh = object : Runnable {
        override fun run() {
            render()
            handler.postDelayed(this, REFRESH_MS)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)
        settings = Settings(this)
        device = DeviceInfo.detect(this)
        status = findViewById(R.id.status)
        details = findViewById(R.id.details)
        volumeLabel = findViewById(R.id.volume_label)
        latencyLabel = findViewById(R.id.latency_label)
        output = findViewById(R.id.output)

        findViewById<TextView>(R.id.version).text = getString(
            R.string.version_fmt,
            packageManager.getPackageInfo(packageName, 0).versionName,
            device.name,
            "${device.manufacturer} ${device.model} · ${device.platform.id} · API ${device.sdkInt}",
        )

        findViewById<SeekBar>(R.id.volume).apply {
            max = 20
            progress = settings.volumePercent / 5
            setOnSeekBarChangeListener(onChange { settings.volumePercent = it * 5 })
        }
        findViewById<SeekBar>(R.id.latency).apply {
            max = (Settings.MAX_LATENCY - Settings.MIN_LATENCY) / 10
            progress = (settings.latencyMs - Settings.MIN_LATENCY) / 10
            setOnSeekBarChangeListener(onChange { settings.latencyMs = Settings.MIN_LATENCY + it * 10 })
        }
        // Only devices with a built-in speaker (such as the Fire TV Cube) get a choice.
        output.visibility = if (device.builtInSpeaker != null) View.VISIBLE else View.GONE
        output.setOnClickListener {
            settings.output = if (settings.output == Settings.Output.BUILT_IN_SPEAKER) {
                Settings.Output.SYSTEM
            } else {
                Settings.Output.BUILT_IN_SPEAKER
            }
            SpeakerService.instance?.speaker?.applySettings()
            render()
        }
        findViewById<Button>(R.id.test_tone).setOnClickListener { playTestTone() }

        Foreground.start(this, Intent(this, SpeakerService::class.java))
        handleIntent(intent)
    }

    override fun onResume() {
        super.onResume()
        handler.post(refresh)
    }

    override fun onPause() {
        handler.removeCallbacks(refresh)
        super.onPause()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleIntent(intent)
    }

    /** `adb shell am start -n <pkg>/.MainActivity --ez test_tone true [--ei tone_ms 10000]`. */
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

    private fun onChange(apply: (Int) -> Unit) = object : SeekBar.OnSeekBarChangeListener {
        override fun onProgressChanged(bar: SeekBar, progress: Int, fromUser: Boolean) {
            if (!fromUser) return
            apply(progress)
            SpeakerService.instance?.speaker?.applySettings()
            render()
        }

        override fun onStartTrackingTouch(bar: SeekBar) {}
        override fun onStopTrackingTouch(bar: SeekBar) {}
    }

    private fun render() {
        volumeLabel.text = getString(R.string.volume_fmt, settings.volumePercent)
        latencyLabel.text = getString(R.string.latency_fmt, settings.latencyMs)
        output.text = getString(
            R.string.output_fmt,
            getString(
                if (settings.output == Settings.Output.BUILT_IN_SPEAKER) R.string.output_speaker else R.string.output_system,
            ),
        )

        val speaker = SpeakerService.instance?.speaker
        val s = speaker?.status()
        status.text = when {
            speaker == null -> getString(R.string.status_starting)
            s?.sender != null -> getString(R.string.status_playing, s.sender)
            s?.toneActive == true -> getString(R.string.test_tone)
            else -> getString(R.string.status_idle)
        }
        val st = s?.stats
        details.text = if (s?.sender == null || st == null) {
            getString(R.string.details_idle)
        } else {
            getString(
                R.string.details_fmt,
                s.codec?.uppercase(), s.senderAddress ?: "?", st.state.name.lowercase(),
                st.bufferMs, st.targetMs, s.outputLatencyMs ?: 0.0,
                st.bufferMs + (s.outputLatencyMs ?: 0.0),
                st.lossPercent, st.lost, st.late, st.underruns, st.jitterMs, st.driftPpm,
            )
        }
    }

    companion object {
        const val EXTRA_TEST_TONE = "test_tone"
        private const val REFRESH_MS = 500L
    }
}
