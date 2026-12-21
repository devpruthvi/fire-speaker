package io.github.nvpr.firespeaker

import android.content.Context
import android.content.SharedPreferences
import kotlin.math.pow

/** User settings, persisted in SharedPreferences. */
class Settings(context: Context) {
    enum class Output { BUILT_IN_SPEAKER, SYSTEM }

    private val prefs: SharedPreferences = context.getSharedPreferences("settings", Context.MODE_PRIVATE)

    /** Receiver volume in percent, as on a volume slider (mapped cubically, like PipeWire). */
    var volumePercent: Int
        get() = prefs.getInt(KEY_VOLUME, DEFAULT_VOLUME)
        set(value) = prefs.edit().putInt(KEY_VOLUME, value.coerceIn(0, 100)).apply()

    val volumeGain: Float get() = (volumePercent / 100.0).pow(3).toFloat()

    /** Jitter-buffer target used when the sender doesn't ask for one. */
    var latencyMs: Int
        get() = prefs.getInt(KEY_LATENCY, DEFAULT_LATENCY)
        set(value) = prefs.edit().putInt(KEY_LATENCY, value.coerceIn(MIN_LATENCY, MAX_LATENCY)).apply()

    /** Where audio plays. The built-in speaker is the default on devices that have one. */
    var output: Output
        get() = runCatching { Output.valueOf(prefs.getString(KEY_OUTPUT, null)!!) }.getOrDefault(Output.BUILT_IN_SPEAKER)
        set(value) = prefs.edit().putString(KEY_OUTPUT, value.name).apply()

    companion object {
        const val MIN_LATENCY = 20
        const val MAX_LATENCY = 150
        private const val DEFAULT_LATENCY = 40
        private const val DEFAULT_VOLUME = 50
        private const val KEY_VOLUME = "volume_percent"
        private const val KEY_LATENCY = "latency_ms"
        private const val KEY_OUTPUT = "output"
    }
}
