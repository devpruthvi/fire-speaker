package io.github.nvpr.firespeaker.core.protocol

/**
 * Fire Speaker wire protocol, version 1. See docs/protocol.md.
 *
 * Media: RTP over UDP to [MEDIA_PORT]. Control: one JSON object per UDP
 * datagram to [CONTROL_PORT]; the receiver replies to the source address.
 */
object Protocol {
    const val VERSION = 1
    const val SERVICE_TYPE = "_firespeaker._udp"
    const val CONTROL_PORT = 5005
    const val MEDIA_PORT = 5004

    /** Dynamic RTP payload types (RFC 3551 has no static 48 kHz stereo L16). */
    const val PT_L16 = 96
    const val PT_OPUS = 97

    const val CODEC_L16 = "l16"
    const val CODEC_OPUS = "opus"

    /** Playback stops when the sender has been silent on the control channel this long. */
    const val KEEPALIVE_TIMEOUT_MS = 3000L
}
