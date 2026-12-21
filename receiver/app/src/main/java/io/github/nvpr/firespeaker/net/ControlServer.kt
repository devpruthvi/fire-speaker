package io.github.nvpr.firespeaker.net

import android.util.Log
import io.github.nvpr.firespeaker.core.protocol.Protocol
import org.json.JSONException
import org.json.JSONObject
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetSocketAddress
import java.net.SocketAddress
import java.net.SocketException
import java.net.SocketTimeoutException

/**
 * The UDP/JSON control channel on [Protocol.CONTROL_PORT]. Each datagram holds
 * one JSON object; [Handler.onMessage] may return a reply, which goes back to
 * the sender's address. [Handler.onTick] runs at least twice a second for timeouts.
 */
class ControlServer(private val handler: Handler) {
    interface Handler {
        fun onMessage(message: JSONObject, from: SocketAddress): JSONObject?
        fun onTick()
    }

    private val socket = DatagramSocket(null).apply {
        reuseAddress = true
        soTimeout = 500
        bind(InetSocketAddress(Protocol.CONTROL_PORT))
    }
    private val thread = Thread({ loop() }, "control")

    fun start() = thread.start()

    fun close() {
        socket.close()
        thread.join(1000)
    }

    /** Sends an unsolicited message, such as a stop notice. */
    fun send(message: JSONObject, to: SocketAddress) {
        val bytes = message.toString().toByteArray()
        try {
            socket.send(DatagramPacket(bytes, bytes.size, to))
        } catch (e: Exception) {
            Log.w(TAG, "send to $to failed: $e")
        }
    }

    private fun loop() {
        val buf = ByteArray(8192)
        val packet = DatagramPacket(buf, buf.size)
        while (!socket.isClosed) {
            try {
                packet.setLength(buf.size)
                socket.receive(packet)
                val message = JSONObject(String(buf, 0, packet.length, Charsets.UTF_8))
                handler.onMessage(message, packet.socketAddress)?.let { send(it, packet.socketAddress) }
            } catch (e: SocketTimeoutException) {
                // fall through to the tick
            } catch (e: JSONException) {
                Log.w(TAG, "ignoring malformed control message from ${packet.socketAddress}")
            } catch (e: SocketException) {
                break
            } catch (e: Exception) {
                Log.e(TAG, "control message failed", e)
            }
            handler.onTick()
        }
        Log.i(TAG, "stopped")
    }

    private companion object {
        const val TAG = "ControlServer"
    }
}
