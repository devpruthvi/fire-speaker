package io.github.nvpr.firespeaker.core.codec

import io.github.jaredmdobson.concentus.OpusApplication
import io.github.jaredmdobson.concentus.OpusEncoder
import kotlin.math.PI
import kotlin.math.sin
import kotlin.math.sqrt
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class OpusDecoderTest {
    private val frames = 480 // 10 ms

    private fun sine(block: Int) = ShortArray(frames * 2) {
        val n = block * frames + it / 2
        (sin(2 * PI * 440 * n / 48_000) * 16_000).toInt().toShort()
    }

    private fun rms(pcm: ShortArray, frames: Int): Double {
        var sum = 0.0
        for (i in 0 until frames * 2) sum += pcm[i].toDouble() * pcm[i]
        return sqrt(sum / (frames * 2))
    }

    @Test
    fun `decodes 10 ms packets and conceals a lost one`() {
        val encoder = OpusEncoder(48_000, 2, OpusApplication.OPUS_APPLICATION_RESTRICTED_LOWDELAY).apply {
            bitrate = 256_000
        }
        val decoder = OpusDecoder()
        val packet = ByteArray(1500)
        val out = ShortArray(4096)
        var lastRms = 0.0
        for (block in 0 until 20) {
            val len = encoder.encode(sine(block), 0, frames, packet, 0, packet.size)
            assertEquals(frames, decoder.decode(packet, 0, len, out))
            lastRms = rms(out, frames)
        }
        // 16000-amplitude sine: RMS ≈ 11314.
        assertTrue(lastRms in 10_000.0..12_500.0, "rms $lastRms")

        assertEquals(frames, decoder.conceal(out, frames))
        assertTrue(rms(out, frames) > 1_000, "concealment continues the signal")
    }

    @Test
    fun `rejects garbage`() {
        val out = ShortArray(4096)
        val garbage = ByteArray(3) { 0xFF.toByte() }
        assertEquals(-1, OpusDecoder().decode(garbage, 0, garbage.size, out))
    }
}
