package io.github.nvpr.firespeaker.core.jitter

import io.github.nvpr.firespeaker.core.audio.Format
import io.github.nvpr.firespeaker.core.audio.FrameSource
import io.github.nvpr.firespeaker.core.codec.Decoder
import io.github.nvpr.firespeaker.core.rtp.SequenceUnwrapper
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

/**
 * Adaptive jitter buffer and playout clock.
 *
 * The network thread calls [insert]; the audio thread calls [read], which is
 * paced by the device's audio clock. The engine:
 *  - reorders packets by sequence number and discards late or duplicate ones;
 *  - waits until [targetMs] of audio is buffered before playing;
 *  - conceals lost packets through the [Decoder];
 *  - raises the target after underruns and when jitter grows, and lowers it
 *    slowly when the network is calm;
 *  - corrects sender/receiver clock drift by dropping or duplicating single
 *    frames (interpolated), and skips ahead after a large backlog.
 */
class PlayoutEngine(
    private val decoder: Decoder,
    /** Frames per RTP packet: 240 for 5 ms L16, 480 for 10 ms Opus. */
    val packetFrames: Int,
    config: Config = Config(),
    /** Monotonic clock in milliseconds. */
    private val clockMs: () -> Double = { System.nanoTime() / 1e6 },
) : FrameSource {
    data class Config(val targetMs: Int = 40, val minMs: Int = 20, val maxMs: Int = 150)

    enum class State { BUFFERING, PLAYING }

    data class Stats(
        val state: State,
        val targetMs: Double,
        val bufferMs: Double,
        val jitterMs: Double,
        val received: Long,
        val played: Long,
        val lost: Long,
        val late: Long,
        val duplicates: Long,
        val underruns: Long,
        val skipped: Long,
        /** Positive: the sender's clock runs fast relative to ours. */
        val driftPpm: Double,
    ) {
        val lossPercent: Double get() = if (played + lost == 0L) 0.0 else 100.0 * lost / (played + lost)
    }

    private val lock = Any()
    private val buffer = JitterBuffer()
    private val unwrapper = SequenceUnwrapper()
    private val packetMs = packetFrames.toDouble() / Format.FRAMES_PER_MS

    private var config = config
    private var state = State.BUFFERING
    private var next = JitterBuffer.EMPTY
    private var targetMs = config.targetMs.toDouble()
    private var meanDepthMs = targetMs
    private var driftAccumulator = 0.0
    private var concealedInRow = 0
    private var starved = false
    private var lastAdaptMs = clockMs()

    private var jitterMs = 0.0
    private var lastTransitMs = Double.NaN

    private var received = 0L
    private var played = 0L
    private var lost = 0L
    private var late = 0L
    private var duplicates = 0L
    private var underruns = 0L
    private var skipped = 0L
    private var framesOut = 0L
    private var framesAdjusted = 0L

    /** Called from the network thread for every RTP packet of the session. */
    fun insert(sequence: Int, timestamp: Long, marker: Boolean, payload: ByteArray, offset: Int, length: Int) {
        val now = clockMs()
        synchronized(lock) {
            received++
            val seq = unwrapper.unwrap(sequence)

            if (starved) {
                starved = false
                if (!marker) onUnderrun(now)
            }
            updateJitter(now, timestamp, marker)

            if (state == State.PLAYING && seq >= next + buffer.capacity) {
                // Far ahead of the playout point: the sender restarted or we stalled. Start over.
                resetLocked()
            }
            when (buffer.insert(seq, marker, payload, offset, length)) {
                JitterBuffer.Insert.LATE -> late++
                JitterBuffer.Insert.DUPLICATE -> duplicates++
                else -> {}
            }
        }
    }

    override fun read(out: ShortArray, maxFrames: Int): Int {
        val now = clockMs()
        synchronized(lock) {
            adaptTarget(now)
            if (state == State.BUFFERING && !startIfReady()) {
                return silence(out, min(maxFrames, packetFrames))
            }
            return playOne(out)
        }
    }

    fun setBaseTarget(ms: Int) {
        synchronized(lock) {
            val clamped = ms.coerceIn(config.minMs, config.maxMs)
            config = config.copy(targetMs = clamped)
            targetMs = max(clamped.toDouble(), min(config.maxMs.toDouble(), 3 * jitterMs))
        }
    }

    fun reset() = synchronized(lock) { resetLocked() }

    fun stats(): Stats = synchronized(lock) {
        Stats(
            state, targetMs, if (state == State.PLAYING) meanDepthMs else bufferedMs(), jitterMs,
            received, played, lost, late, duplicates, underruns, skipped,
            if (framesOut == 0L) 0.0 else framesAdjusted * 1e6 / framesOut,
        )
    }

    private fun resetLocked() {
        buffer.clear()
        unwrapper.reset()
        decoder.reset()
        state = State.BUFFERING
        next = JitterBuffer.EMPTY
        starved = false
        concealedInRow = 0
        driftAccumulator = 0.0
        lastTransitMs = Double.NaN
    }

    /** Audio available from the lowest buffered packet, in ms. */
    private fun bufferedMs(): Double {
        if (buffer.size == 0) return 0.0
        return (buffer.highest - buffer.lowest() + 1) * packetMs
    }

    private fun startIfReady(): Boolean {
        if (buffer.size == 0 || bufferedMs() < targetMs) return false
        next = buffer.lowest()
        buffer.dropBelow(next)
        if (buffer.marker(next)) decoder.reset()
        state = State.PLAYING
        meanDepthMs = bufferedMs()
        concealedInRow = 0
        return true
    }

    private fun playOne(out: ShortArray): Int {
        val depthMs = (buffer.highest - next + 1) * packetMs
        meanDepthMs += (depthMs - meanDepthMs) * min(1.0, packetMs / DEPTH_SMOOTHING_MS)

        // A burst after a stall leaves far too much buffered: skip ahead to the target.
        if (depthMs > max(2 * targetMs, targetMs + SKIP_EXCESS_MS)) {
            val keep = (targetMs / packetMs).toLong().coerceAtLeast(1)
            val newNext = buffer.highest - keep + 1
            skipped += newNext - next
            buffer.dropBelow(newNext)
            next = newNext
            meanDepthMs = targetMs
            decoder.reset()
        }

        var frames: Int
        if (buffer.has(next)) {
            frames = decoder.decode(buffer.payload(next), 0, buffer.length(next), out)
            if (frames < 0) {
                frames = decoder.conceal(out, packetFrames)
                lost++
            } else {
                played++
            }
            concealedInRow = 0
        } else if (buffer.highest > next || concealedInRow < STARVE_CONCEAL_PACKETS) {
            // Lost, or not here yet: conceal briefly before giving up on continuity.
            frames = decoder.conceal(out, packetFrames)
            if (buffer.highest > next) lost++
            concealedInRow++
        } else {
            // Nothing left: wait for the buffer to refill (or the next talkspurt).
            state = State.BUFFERING
            starved = true
            return silence(out, packetFrames)
        }
        buffer.consume(next)
        next++

        frames = correctDrift(out, frames)
        framesOut += frames
        return frames
    }

    /** Drops or duplicates at most one frame per packet to hold the buffer at the target. */
    private fun correctDrift(out: ShortArray, frames: Int): Int {
        val error = meanDepthMs - targetMs
        val rate = if (abs(error) < DRIFT_DEADBAND_MS) {
            0.0
        } else {
            ((error - DRIFT_DEADBAND_MS * Math.signum(error)) / DRIFT_FULL_RATE_MS).coerceIn(-1.0, 1.0)
        }
        driftAccumulator += rate
        return when {
            driftAccumulator >= 1.0 && frames > 2 -> {
                driftAccumulator -= 1.0
                framesAdjusted++
                FrameAdjust.drop(out, frames)
            }
            driftAccumulator <= -1.0 && (frames + 1) * Format.CHANNELS <= out.size -> {
                driftAccumulator += 1.0
                framesAdjusted--
                FrameAdjust.duplicate(out, frames)
            }
            else -> frames
        }
    }

    private fun onUnderrun(now: Double) {
        underruns++
        targetMs = min(config.maxMs.toDouble(), targetMs + UNDERRUN_STEP_MS)
        lastAdaptMs = now
    }

    /** Lowers the target again after a calm period, never below the base or the jitter floor. */
    private fun adaptTarget(now: Double) {
        if (now - lastAdaptMs < CALM_PERIOD_MS) return
        lastAdaptMs = now
        val floor = max(config.targetMs.toDouble(), min(config.maxMs.toDouble(), 3 * jitterMs))
        targetMs = max(floor, targetMs - DECAY_STEP_MS)
    }

    /** RFC 3550 interarrival jitter, in ms. */
    private fun updateJitter(now: Double, timestamp: Long, marker: Boolean) {
        val transit = now - timestamp.toDouble() / Format.FRAMES_PER_MS
        if (!marker && !lastTransitMs.isNaN()) {
            var d = abs(transit - lastTransitMs)
            if (d > JITTER_OUTLIER_MS) d = JITTER_OUTLIER_MS
            jitterMs += (d - jitterMs) / 16
            val floor = min(config.maxMs.toDouble(), 3 * jitterMs)
            if (floor > targetMs) targetMs = floor
        }
        lastTransitMs = transit
    }

    private fun silence(out: ShortArray, frames: Int): Int {
        out.fill(0, 0, frames * Format.CHANNELS)
        return frames
    }

    private companion object {
        const val DEPTH_SMOOTHING_MS = 2000.0
        const val DRIFT_DEADBAND_MS = 2.0
        const val DRIFT_FULL_RATE_MS = 20.0
        const val SKIP_EXCESS_MS = 60.0
        const val STARVE_CONCEAL_PACKETS = 2
        const val UNDERRUN_STEP_MS = 10.0
        const val DECAY_STEP_MS = 5.0
        const val CALM_PERIOD_MS = 30_000.0
        const val JITTER_OUTLIER_MS = 100.0
    }
}
