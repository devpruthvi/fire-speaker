package io.github.nvpr.firespeaker.core.audio

/** Supplies interleaved stereo 16-bit PCM to the audio output. */
fun interface FrameSource {
    /**
     * Writes between 1 and [maxFrames] frames into [out] (interleaved, so
     * `2 * frames` samples) and returns the number of frames written.
     * Called on the audio thread: must not block or allocate.
     */
    fun read(out: ShortArray, maxFrames: Int): Int
}
