package io.github.nvpr.firespeaker.core.rtp

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class RtpHeaderTest {
    private fun packet(seq: Int, ts: Long, ssrc: Long, marker: Boolean, pt: Int, payload: Int) =
        ByteArray(12 + payload).also {
            it[0] = 0x80.toByte()
            it[1] = ((if (marker) 0x80 else 0) or pt).toByte()
            it[2] = (seq shr 8).toByte(); it[3] = seq.toByte()
            for (i in 0..3) it[4 + i] = (ts shr (24 - 8 * i)).toByte()
            for (i in 0..3) it[8 + i] = (ssrc shr (24 - 8 * i)).toByte()
        }

    @Test
    fun `parses fixed header`() {
        val h = RtpHeader()
        val p = packet(0xFFFE, 0xFFFF_FFF0, 0xDEAD_BEEF, marker = true, pt = 96, payload = 960)
        assertTrue(h.parse(p, p.size))
        assertEquals(0xFFFE, h.sequence)
        assertEquals(0xFFFF_FFF0, h.timestamp)
        assertEquals(0xDEAD_BEEF, h.ssrc)
        assertTrue(h.marker)
        assertEquals(96, h.payloadType)
        assertEquals(12, h.payloadOffset)
        assertEquals(960, h.payloadLength)
    }

    @Test
    fun `skips csrc and extension, strips padding`() {
        val p = ByteArray(12 + 4 + 8 + 10 + 2)
        p[0] = (0x80 or 0x20 or 0x10 or 1).toByte() // padding, extension, 1 CSRC
        p[1] = 97
        p[16 + 3] = 1 // extension length: 1 word
        p[p.size - 1] = 2 // 2 padding bytes
        val h = RtpHeader()
        assertTrue(h.parse(p, p.size))
        assertEquals(12 + 4 + 8, h.payloadOffset)
        assertEquals(10, h.payloadLength)
    }

    @Test
    fun `rejects non RTP`() {
        val h = RtpHeader()
        assertFalse(h.parse(ByteArray(8), 8))
        assertFalse(h.parse(ByteArray(20), 20)) // version 0
    }

    @Test
    fun `unwraps sequence numbers across the 16-bit boundary`() {
        val u = SequenceUnwrapper()
        assertEquals(65534, u.unwrap(65534))
        assertEquals(65535, u.unwrap(65535))
        assertEquals(65536, u.unwrap(0))
        assertEquals(65535, u.unwrap(65535)) // late packet from before the wrap
        assertEquals(65537, u.unwrap(1))
    }
}
