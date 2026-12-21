package io.github.nvpr.firespeaker.core.audio

import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class ToneSourceTest {
    @Test
    fun `tone has the requested length and level, then silence`() {
        val tone = ToneSource(durationMs = 100, amplitude = 0.5)
        val buf = ShortArray(480)
        var frames = 0
        var peak = 0
        while (!tone.finished) {
            val n = tone.read(buf, 240)
            for (i in 0 until 2 * n) peak = maxOf(peak, abs(buf[i].toInt()))
            frames += n
        }
        assertEquals(100 * Format.FRAMES_PER_MS, frames)
        assertTrue(peak in 16_000..16_384, "peak $peak")

        tone.read(buf, 240)
        assertTrue(buf.all { it == 0.toShort() })
    }

    @Test
    fun `fades in from silence`() {
        val tone = ToneSource(durationMs = 100)
        val buf = ShortArray(2)
        tone.read(buf, 1)
        assertEquals(0, buf[0].toInt())
    }
}
