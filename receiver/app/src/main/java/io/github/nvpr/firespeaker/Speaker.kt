package io.github.nvpr.firespeaker

import android.os.SystemClock
import android.util.Log
import io.github.nvpr.firespeaker.audio.AudioOutput
import io.github.nvpr.firespeaker.core.audio.Format
import io.github.nvpr.firespeaker.core.audio.ToneSource
import io.github.nvpr.firespeaker.core.codec.Decoder
import io.github.nvpr.firespeaker.core.codec.L16Decoder
import io.github.nvpr.firespeaker.core.codec.OpusDecoder
import io.github.nvpr.firespeaker.core.jitter.PlayoutEngine
import io.github.nvpr.firespeaker.core.protocol.Protocol
import io.github.nvpr.firespeaker.net.ControlServer
import io.github.nvpr.firespeaker.net.MediaReceiver
import io.github.nvpr.firespeaker.platform.DeviceInfo
import org.json.JSONArray
import org.json.JSONObject
import java.net.InetSocketAddress
import java.net.SocketAddress

/**
 * The receiver: accepts one sender session at a time over the control channel,
 * plays its RTP stream, and reports status. Platform-neutral apart from audio
 * routing, which comes from [DeviceInfo] and [Settings].
 */
class Speaker(
    private val settings: Settings,
    private val device: DeviceInfo,
    /** Called (on any thread) when playback starts or stops, or the sender changes. */
    private val onChange: (Status) -> Unit,
) : ControlServer.Handler {

    data class Status(
        val sender: String?,
        val senderAddress: String?,
        val codec: String?,
        val stats: PlayoutEngine.Stats?,
        val outputLatencyMs: Double?,
        val outputBufferMs: Double?,
        val toneActive: Boolean,
    ) {
        val playing: Boolean get() = sender != null
    }

    private class StreamFormat(val codec: String, val payloadType: Int, val ptimeMs: Int, val latencyMs: Int?)

    private class Session(val id: Long, val sender: String, val from: SocketAddress) {
        @Volatile var lastSeen = SystemClock.elapsedRealtime()
        var format: StreamFormat? = null
        var engine: PlayoutEngine? = null
        var output: AudioOutput? = null
        var senderGain = 1f
        var senderMuted = false
    }

    private val lock = Any()
    private var session: Session? = null
    private var tone: AudioOutput? = null
    private var toneEndsAt = 0L

    private val media = MediaReceiver()
    private val control = ControlServer(this)

    val codecs: List<String> = listOf(Protocol.CODEC_L16, Protocol.CODEC_OPUS)

    fun start() {
        media.start()
        control.start()
        Log.i(TAG, "listening: control ${Protocol.CONTROL_PORT}/udp, media ${Protocol.MEDIA_PORT}/udp")
    }

    fun stop() {
        control.close()
        media.close()
        synchronized(lock) {
            endSession("receiver stopped", notifySender = false)
            stopTone()
        }
    }

    fun status(): Status = synchronized(lock) {
        val s = session
        Status(
            sender = s?.sender,
            senderAddress = (s?.from as? InetSocketAddress)?.address?.hostAddress,
            codec = s?.format?.codec,
            stats = s?.engine?.stats(),
            outputLatencyMs = s?.output?.pipelineLatencyMs(),
            outputBufferMs = s?.output?.bufferMs,
            toneActive = tone != null,
        )
    }

    /** Re-applies volume, output and latency settings. */
    fun applySettings() = synchronized(lock) {
        session?.let { s ->
            applyVolume(s)
            if (s.format?.latencyMs == null) s.engine?.setBaseTarget(settings.latencyMs)
            if (s.output != null) restartOutput(s)
        }
        tone?.setVolume(settings.volumeGain)
    }

    fun playTestTone(durationMs: Int) = synchronized(lock) {
        if (session != null) {
            Log.i(TAG, "not playing the test tone: a sender is streaming")
            return
        }
        stopTone()
        Log.i(TAG, "playing test tone for $durationMs ms")
        tone = AudioOutput(ToneSource(durationMs = durationMs), preferredDevice()).apply {
            setVolume(settings.volumeGain)
            start()
        }
        toneEndsAt = SystemClock.elapsedRealtime() + durationMs + TONE_TAIL_MS
        onChange(statusLocked())
    }

    // ---- control channel ----

    override fun onMessage(message: JSONObject, from: SocketAddress): JSONObject? = synchronized(lock) {
        val type = message.optString("type")
        val id = message.optLong("session", -1)
        if (type == "hello") return hello(id, message, from)

        val s = session
        if (s == null || s.id != id) {
            return if (type == "stop") null else error(id, "unknown session")
        }
        s.lastSeen = SystemClock.elapsedRealtime()
        when (type) {
            "format" -> format(s, message)
            "keepalive" -> {
                volume(s, message)
                statusReply(s)
            }
            "volume" -> {
                volume(s, message)
                null
            }
            "stop" -> {
                endSession("sender stopped", notifySender = false)
                null
            }
            else -> error(id, "unknown message type '$type'")
        }
    }

    override fun onTick() = synchronized(lock) {
        val now = SystemClock.elapsedRealtime()
        session?.let {
            if (now - it.lastSeen > Protocol.KEEPALIVE_TIMEOUT_MS) endSession("keepalive timeout", notifySender = false)
        }
        if (tone != null && now > toneEndsAt) {
            stopTone()
            onChange(statusLocked())
        }
    }

    private fun hello(id: Long, message: JSONObject, from: SocketAddress): JSONObject {
        if (id !in 0..0xFFFF_FFFFL) return error(id, "invalid session id")
        val current = session
        if (current == null || current.id != id) {
            if (current != null) endSession("taken over by another sender", notifySender = true)
            stopTone()
            val name = message.optString("sender").ifBlank { from.toString() }
            session = Session(id, name, from)
            Log.i(TAG, "session ${id.toString(16)} from $name ($from)")
        }
        session!!.lastSeen = SystemClock.elapsedRealtime()
        return JSONObject()
            .put("type", "welcome")
            .put("v", Protocol.VERSION)
            .put("session", id)
            .put("receiver", device.name)
            .put("model", "${device.manufacturer} ${device.model}")
            .put("platform", device.platform.id)
            .put("codecs", JSONArray(codecs))
            .put("media_port", Protocol.MEDIA_PORT)
    }

    private fun format(s: Session, message: JSONObject): JSONObject {
        val codec = message.optString("codec")
        if (codec !in codecs) return error(s.id, "unsupported codec '$codec'")
        if (message.optInt("rate") != Format.SAMPLE_RATE || message.optInt("channels") != Format.CHANNELS) {
            return error(s.id, "only ${Format.SAMPLE_RATE} Hz stereo is supported")
        }
        val ptime = message.optInt("ptime_ms")
        if (ptime !in 1..40) return error(s.id, "invalid ptime_ms $ptime")
        val latency = if (message.has("latency_ms") && !message.isNull("latency_ms")) {
            message.getInt("latency_ms").coerceIn(Settings.MIN_LATENCY, Settings.MAX_LATENCY)
        } else {
            null
        }
        val format = StreamFormat(codec, message.optInt("payload_type"), ptime, latency)
        val old = s.format
        if (old == null || old.codec != format.codec || old.payloadType != format.payloadType || old.ptimeMs != format.ptimeMs) {
            startPlayback(s, format)
        } else if (old.latencyMs != format.latencyMs) {
            s.format = format
            s.engine?.setBaseTarget(format.latencyMs ?: settings.latencyMs)
        }
        return JSONObject().put("type", "format_ok").put("session", s.id)
    }

    private fun volume(s: Session, message: JSONObject) {
        if (message.has("volume")) s.senderGain = message.optDouble("volume", 1.0).toFloat()
        if (message.has("muted")) s.senderMuted = message.optBoolean("muted", false)
        applyVolume(s)
    }

    private fun statusReply(s: Session): JSONObject {
        val reply = JSONObject()
            .put("type", "status")
            .put("session", s.id)
            .put("format", s.format != null)
        val stats = s.engine?.stats() ?: return reply
        return reply
            .put("state", stats.state.name.lowercase())
            .put("buffer_ms", round1(stats.bufferMs))
            .put("target_ms", round1(stats.targetMs))
            .put("jitter_ms", round1(stats.jitterMs))
            .put("output_ms", round1(s.output?.pipelineLatencyMs() ?: 0.0))
            .put("received", stats.received)
            .put("lost", stats.lost)
            .put("late", stats.late)
            .put("underruns", stats.underruns)
            .put("loss_pct", round1(stats.lossPercent))
            .put("drift_ppm", round1(stats.driftPpm))
    }

    private fun error(id: Long, text: String) =
        JSONObject().put("type", "error").put("session", id).put("message", text)

    // ---- playback ----

    private fun startPlayback(s: Session, format: StreamFormat) {
        stopPlayback(s)
        val decoder: Decoder = when (format.codec) {
            Protocol.CODEC_L16 -> L16Decoder()
            Protocol.CODEC_OPUS -> OpusDecoder()
            else -> error("unreachable: ${format.codec}")
        }
        val engine = PlayoutEngine(
            decoder,
            packetFrames = format.ptimeMs * Format.FRAMES_PER_MS,
            config = PlayoutEngine.Config(
                targetMs = format.latencyMs ?: settings.latencyMs,
                minMs = Settings.MIN_LATENCY,
                maxMs = Settings.MAX_LATENCY,
            ),
        )
        s.format = format
        s.engine = engine
        media.target = MediaReceiver.Target(s.id, format.payloadType, engine)
        restartOutput(s)
        Log.i(TAG, "playing ${format.codec} ${format.ptimeMs} ms packets, target ${format.latencyMs ?: settings.latencyMs} ms")
        onChange(statusLocked())
    }

    private fun restartOutput(s: Session) {
        s.output?.release()
        // Silence keeps flowing while the sender is quiet, so the output never drops into standby.
        s.output = AudioOutput(s.engine!!, preferredDevice()).also {
            applyVolume(s, it)
            it.start()
        }
    }

    private fun stopPlayback(s: Session) {
        media.target = null
        s.output?.release()
        s.output = null
        s.engine = null
    }

    private fun endSession(reason: String, notifySender: Boolean) {
        val s = session ?: return
        Log.i(TAG, "session ${s.id.toString(16)} ended: $reason")
        if (notifySender) control.send(JSONObject().put("type", "stop").put("session", s.id).put("reason", reason), s.from)
        stopPlayback(s)
        session = null
        onChange(statusLocked())
    }

    private fun stopTone() {
        tone?.release()
        tone = null
    }

    private fun applyVolume(s: Session, output: AudioOutput? = s.output) {
        val gain = if (s.senderMuted) 0f else settings.volumeGain * s.senderGain.coerceIn(0f, 1f)
        output?.setVolume(gain)
    }

    private fun preferredDevice() =
        if (settings.output == Settings.Output.BUILT_IN_SPEAKER) device.builtInSpeaker else null

    private fun statusLocked(): Status {
        val s = session
        return Status(s?.sender, null, s?.format?.codec, null, null, null, tone != null)
    }

    private fun round1(v: Double) = Math.round(v * 10) / 10.0

    private companion object {
        const val TAG = "Speaker"
        const val TONE_TAIL_MS = 300L
    }
}
