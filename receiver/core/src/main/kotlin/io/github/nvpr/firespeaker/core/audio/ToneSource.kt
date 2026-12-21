package io.github.nvpr.firespeaker.core.audio

import kotlin.math.PI
import kotlin.math.min
import kotlin.math.sin

/**
 * A sine test tone with short fades, followed by silence. [finished] turns true
 * once the whole tone has been read.
 */
class ToneSource(
    private val frequencyHz: Double = 440.0,
    durationMs: Int = 2000,
    private val amplitude: Double = 0.25, // -12 dBFS
    private val blockFrames: Int = 240,
) : FrameSource {
    private val totalFrames = durationMs.toLong() * Format.FRAMES_PER_MS
    private val fadeFrames = 10L * Format.FRAMES_PER_MS
    private var position = 0L

    val finished: Boolean get() = position >= totalFrames

    override fun read(out: ShortArray, maxFrames: Int): Int {
        val frames = min(maxFrames, blockFrames)
        for (i in 0 until frames) {
            val n = position + i
            val value = if (n < totalFrames) {
                val fade = min(1.0, min(n, totalFrames - 1 - n).toDouble() / fadeFrames)
                (sin(2 * PI * frequencyHz * n / Format.SAMPLE_RATE) * amplitude * fade * Short.MAX_VALUE).toInt()
            } else {
                0
            }
            out[2 * i] = value.toShort()
            out[2 * i + 1] = value.toShort()
        }
        position += frames
        return frames
    }
}
