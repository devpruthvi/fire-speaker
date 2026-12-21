package io.github.nvpr.firespeaker.core.audio

/** The receiver's only output format: 48 kHz, stereo, 16-bit PCM. */
object Format {
    const val SAMPLE_RATE = 48_000
    const val CHANNELS = 2
    const val FRAMES_PER_MS = SAMPLE_RATE / 1000

    fun framesToMs(frames: Long): Double = frames * 1000.0 / SAMPLE_RATE
}
