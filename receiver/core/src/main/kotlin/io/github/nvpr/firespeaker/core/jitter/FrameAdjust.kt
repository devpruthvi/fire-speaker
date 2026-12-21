package io.github.nvpr.firespeaker.core.jitter

import io.github.nvpr.firespeaker.core.audio.Format

/** Removes or inserts one interleaved stereo frame in place, interpolating to avoid clicks. */
object FrameAdjust {
    /** Merges the two middle frames into their average; returns `frames - 1`. */
    fun drop(pcm: ShortArray, frames: Int): Int {
        require(frames >= 2)
        val c = Format.CHANNELS
        val at = frames / 2
        for (ch in 0 until c) {
            pcm[(at - 1) * c + ch] = ((pcm[(at - 1) * c + ch] + pcm[at * c + ch]) / 2).toShort()
        }
        System.arraycopy(pcm, (at + 1) * c, pcm, at * c, (frames - at - 1) * c)
        return frames - 1
    }

    /** Inserts the average of the two middle frames between them; returns `frames + 1`. */
    fun duplicate(pcm: ShortArray, frames: Int): Int {
        require(frames >= 2 && pcm.size >= (frames + 1) * Format.CHANNELS)
        val c = Format.CHANNELS
        val at = frames / 2
        System.arraycopy(pcm, at * c, pcm, (at + 1) * c, (frames - at) * c)
        for (ch in 0 until c) {
            pcm[at * c + ch] = ((pcm[(at - 1) * c + ch] + pcm[(at + 1) * c + ch]) / 2).toShort()
        }
        return frames + 1
    }
}
