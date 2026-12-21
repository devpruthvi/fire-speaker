package io.github.nvpr.firespeaker.core.codec

/** Turns RTP payloads into interleaved stereo 16-bit PCM. Must not allocate per packet. */
interface Decoder {
    /** Decodes one payload into [out]; returns frames written, or -1 if the payload is invalid. */
    fun decode(payload: ByteArray, offset: Int, length: Int, out: ShortArray): Int

    /** Synthesises [frames] frames to cover a lost packet. */
    fun conceal(out: ShortArray, frames: Int): Int

    /** Forgets codec state, for example at the start of a talkspurt. */
    fun reset()
}
