package io.github.nvpr.firespeaker.net

import android.os.Process
import android.util.Log
import io.github.nvpr.firespeaker.core.jitter.PlayoutEngine
import io.github.nvpr.firespeaker.core.protocol.Protocol
import io.github.nvpr.firespeaker.core.rtp.RtpHeader
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetSocketAddress
import java.net.SocketException

/**
 * Receives RTP on [Protocol.MEDIA_PORT] and feeds packets of the active stream
 * into its [PlayoutEngine]. Reuses one buffer, so it doesn't allocate per packet.
 */
class MediaReceiver {
    /** The stream packets are accepted for; null drops everything. */
    class Target(val ssrc: Long, val payloadType: Int, val engine: PlayoutEngine)

    @Volatile var target: Target? = null

    @Volatile var foreignPackets = 0L
        private set

    private val socket = DatagramSocket(null).apply {
        reuseAddress = true
        receiveBufferSize = 512 * 1024
        bind(InetSocketAddress(Protocol.MEDIA_PORT))
    }
    private val thread = Thread({ loop() }, "rtp-rx")

    fun start() = thread.start()

    fun close() {
        socket.close()
        thread.join(500)
    }

    private fun loop() {
        Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
        val buf = ByteArray(2048)
        val packet = DatagramPacket(buf, buf.size)
        val header = RtpHeader()
        while (!socket.isClosed) {
            try {
                packet.setLength(buf.size)
                socket.receive(packet)
            } catch (e: SocketException) {
                break
            }
            val t = target ?: continue
            if (!header.parse(buf, packet.length)) continue
            if (header.ssrc != t.ssrc || header.payloadType != t.payloadType) {
                foreignPackets++
                continue
            }
            t.engine.insert(header.sequence, header.timestamp, header.marker, buf, header.payloadOffset, header.payloadLength)
        }
        Log.i(TAG, "stopped")
    }

    private companion object {
        const val TAG = "MediaReceiver"
    }
}
