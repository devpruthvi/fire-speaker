package io.github.nvpr.firespeaker.core.codec

import io.github.nvpr.firespeaker.core.audio.Format

/**
 * L16 (RFC 3551): big-endian signed 16-bit PCM, 48 kHz stereo.
 *
 * Lost packets are concealed by repeating the last packet with a falling gain,
 * which then fades to silence.
 */
class L16Decoder(maxFrames: Int = 2048) : Decoder {
    private val last = ShortArray(maxFrames * Format.CHANNELS)
    private var lastFrames = 0
    private var concealed = 0

    override fun decode(payload: ByteArray, offset: Int, length: Int, out: ShortArray): Int {
        val bytesPerFrame = 2 * Format.CHANNELS
        if (length % bytesPerFrame != 0) return -1
        val frames = length / bytesPerFrame
        if (frames * Format.CHANNELS > out.size || frames * Format.CHANNELS > last.size) return -1
        val samples = frames * Format.CHANNELS
        var p = offset
        for (i in 0 until samples) {
            out[i] = ((payload[p].toInt() shl 8) or (payload[p + 1].toInt() and 0xFF)).toShort()
            p += 2
        }
        System.arraycopy(out, 0, last, 0, samples)
        lastFrames = frames
        concealed = 0
        return frames
    }

    override fun conceal(out: ShortArray, frames: Int): Int {
        val samples = frames * Format.CHANNELS
        concealed++
        if (lastFrames == 0 || concealed > MAX_REPEATS) {
            out.fill(0, 0, samples)
            return frames
        }
        // Repeat the last packet, fading from this repeat's gain to the next one's.
        val start = GAIN_STEP_START / concealed
        val end = GAIN_STEP_START / (concealed + 1)
        val lastSamples = lastFrames * Format.CHANNELS
        for (i in 0 until samples) {
            val frame = i / Format.CHANNELS
            val gain = start + (end - start) * frame / frames
            out[i] = (last[i % lastSamples] * gain).toInt().toShort()
        }
        return frames
    }

    override fun reset() {
        lastFrames = 0
        concealed = 0
    }

    private companion object {
        const val MAX_REPEATS = 3
        const val GAIN_STEP_START = 0.7f
    }
}
