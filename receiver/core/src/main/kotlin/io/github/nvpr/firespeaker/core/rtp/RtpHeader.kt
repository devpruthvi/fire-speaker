package io.github.nvpr.firespeaker.core.rtp

/**
 * A parsed RTP header (RFC 3550). Mutable and reused across packets so the
 * receive path doesn't allocate.
 */
class RtpHeader {
    var marker = false
    var payloadType = 0
    /** 16-bit sequence number, 0..65535. */
    var sequence = 0
    /** 32-bit timestamp as an unsigned value. */
    var timestamp = 0L
    /** 32-bit SSRC as an unsigned value. */
    var ssrc = 0L
    var payloadOffset = 0
    var payloadLength = 0

    /** Parses [length] bytes of [buf]; returns false for anything that isn't valid RTP v2. */
    fun parse(buf: ByteArray, length: Int): Boolean {
        if (length < MIN_HEADER) return false
        val b0 = buf[0].toInt() and 0xFF
        if (b0 ushr 6 != 2) return false
        val padding = b0 and 0x20 != 0
        val extension = b0 and 0x10 != 0
        val csrcCount = b0 and 0x0F
        val b1 = buf[1].toInt() and 0xFF
        marker = b1 and 0x80 != 0
        payloadType = b1 and 0x7F
        sequence = u16(buf, 2)
        timestamp = u32(buf, 4)
        ssrc = u32(buf, 8)

        var offset = MIN_HEADER + 4 * csrcCount
        if (extension) {
            if (length < offset + 4) return false
            offset += 4 + 4 * u16(buf, offset + 2)
        }
        var end = length
        if (padding) {
            end -= buf[length - 1].toInt() and 0xFF
        }
        if (offset > end) return false
        payloadOffset = offset
        payloadLength = end - offset
        return true
    }

    companion object {
        const val MIN_HEADER = 12

        private fun u16(b: ByteArray, i: Int) = ((b[i].toInt() and 0xFF) shl 8) or (b[i + 1].toInt() and 0xFF)

        private fun u32(b: ByteArray, i: Int) = (u16(b, i).toLong() shl 16) or u16(b, i + 2).toLong()
    }
}

/** Extends 16-bit RTP sequence numbers to a monotonic 64-bit count across wraps. */
class SequenceUnwrapper {
    private var last = -1L

    fun unwrap(sequence: Int): Long {
        if (last < 0) {
            last = sequence.toLong()
            return last
        }
        val lastLow = (last and 0xFFFF).toInt()
        var delta = sequence - lastLow
        if (delta > 0x8000) delta -= 0x10000
        if (delta < -0x8000) delta += 0x10000
        val extended = last + delta
        if (extended > last) last = extended
        return extended
    }

    fun reset() {
        last = -1L
    }
}
