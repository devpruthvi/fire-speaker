package io.github.nvpr.firespeaker.core.codec

import io.github.jaredmdobson.concentus.OpusException
import io.github.nvpr.firespeaker.core.audio.Format
import kotlin.math.min
import io.github.jaredmdobson.concentus.OpusDecoder as Concentus

/** Opus (RFC 7587) at 48 kHz stereo; lost packets use Opus's own concealment. */
class OpusDecoder : Decoder {
    private val decoder = Concentus(Format.SAMPLE_RATE, Format.CHANNELS)

    override fun decode(payload: ByteArray, offset: Int, length: Int, out: ShortArray): Int = try {
        decoder.decode(payload, offset, length, out, 0, maxFrames(out), false)
    } catch (e: OpusException) {
        -1
    }

    override fun conceal(out: ShortArray, frames: Int): Int = try {
        decoder.decode(null, 0, 0, out, 0, min(frames, maxFrames(out)), false)
    } catch (e: OpusException) {
        out.fill(0, 0, frames * Format.CHANNELS)
        frames
    }

    override fun reset() = decoder.resetState()

    /** Opus packets hold at most 120 ms. */
    private fun maxFrames(out: ShortArray) = min(out.size / Format.CHANNELS, 120 * Format.FRAMES_PER_MS)
}
