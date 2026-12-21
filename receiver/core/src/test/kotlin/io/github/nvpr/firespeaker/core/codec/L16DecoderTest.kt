package io.github.nvpr.firespeaker.core.codec

import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class L16DecoderTest {
    @Test
    fun `decodes big-endian samples`() {
        val payload = byteArrayOf(0x12, 0x34, 0xFF.toByte(), 0xFE.toByte(), 0x80.toByte(), 0x00, 0x7F, 0xFF.toByte())
        val out = ShortArray(4)
        assertEquals(2, L16Decoder().decode(payload, 0, payload.size, out))
        assertEquals(listOf<Short>(0x1234, -2, Short.MIN_VALUE, Short.MAX_VALUE), out.toList())
    }

    @Test
    fun `rejects partial frames`() {
        assertEquals(-1, L16Decoder().decode(ByteArray(6), 0, 6, ShortArray(16)))
    }

    @Test
    fun `concealment fades the last packet to silence`() {
        val d = L16Decoder()
        val payload = ByteArray(240 * 4) { if (it % 2 == 0) 0x40 else 0 } // 0x4000 everywhere
        val out = ShortArray(480)
        d.decode(payload, 0, payload.size, out)
        var previousPeak = Int.MAX_VALUE
        repeat(3) {
            d.conceal(out, 240)
            val peak = out.maxOf { abs(it.toInt()) }
            assertTrue(peak in 1 until previousPeak, "repeat $it peak $peak")
            previousPeak = peak
        }
        d.conceal(out, 240)
        assertTrue(out.all { it == 0.toShort() })
    }
}
