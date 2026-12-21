package io.github.nvpr.firespeaker.core.jitter

import io.github.nvpr.firespeaker.core.codec.L16Decoder
import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/**
 * Packets carry their sequence number in every sample, so the output shows
 * exactly which packet played.
 */
class PlayoutEngineTest {
    private val frames = 240 // 5 ms
    private var now = 0.0
    private fun engine(target: Int = 40) =
        PlayoutEngine(L16Decoder(), frames, PlayoutEngine.Config(targetMs = target), clockMs = { now })

    private fun payload(seq: Int): ByteArray {
        val v = (seq % 30000) + 1
        return ByteArray(frames * 4) { if (it % 2 == 0) (v shr 8).toByte() else v.toByte() }
    }

    private fun PlayoutEngine.send(seq: Int, marker: Boolean = false, ts: Long = seq.toLong() * frames) {
        val p = payload(seq)
        insert(seq and 0xFFFF, ts and 0xFFFF_FFFFL, marker, p, 0, p.size)
    }

    private val out = ShortArray(2048)

    /** Reads one block and returns the value of its first sample (packet seq + 1, 0 for silence). */
    private fun PlayoutEngine.next(): Int {
        val n = read(out, 1024)
        now += n / 48.0
        return out[0].toInt()
    }

    @Test
    fun `buffers to the target, then plays packets in order`() {
        val e = engine(target = 40)
        e.send(0)
        assertEquals(0, e.next()) // buffering: silence
        for (s in 1 until 8) e.send(s)
        val played = (0 until 8).map { e.next() }
        assertEquals((1..8).toList(), played)
        assertEquals(0L, e.stats().lost)
    }

    @Test
    fun `reorders packets`() {
        val e = engine(target = 20)
        listOf(1, 0, 3, 2, 5, 4, 7, 6).forEach { e.send(it) }
        assertEquals((1..8).toList(), (0 until 8).map { e.next() })
    }

    @Test
    fun `conceals a lost packet and counts it`() {
        val e = engine(target = 20)
        (0..9).filter { it != 4 }.forEach { e.send(it) }
        val played = (0 until 10).map { e.next() }
        assertEquals(listOf(1, 2, 3, 4), played.take(4))
        assertTrue(played[4] in 1 until 4, "concealed packet repeats the last one, faded: ${played[4]}")
        assertEquals(listOf(6, 7, 8, 9, 10), played.drop(5))
        val s = e.stats()
        assertEquals(1L, s.lost)
        assertEquals(9L, s.played)
    }

    @Test
    fun `discards late and duplicate packets`() {
        val e = engine(target = 20)
        for (s in 0..5) e.send(s)
        repeat(3) { e.next() }
        e.send(1) // already played
        e.send(4) // already buffered
        val s = e.stats()
        assertEquals(1L, s.late)
        assertEquals(1L, s.duplicates)
    }

    @Test
    fun `handles sequence wrap-around`() {
        val e = engine(target = 20)
        val seqs = (65530..65545).toList()
        seqs.forEach { e.send(it) }
        val played = seqs.map { e.next() }
        assertEquals(seqs.map { it % 30000 + 1 }, played)
    }

    @Test
    fun `underrun raises the target, a new talkspurt does not`() {
        val e = engine(target = 20)
        for (s in 0..3) e.send(s)
        repeat(12) { e.next() } // play 4, conceal 2, then starve
        assertEquals(PlayoutEngine.State.BUFFERING, e.stats().state)
        e.send(4) // continuation without marker: the network was late
        assertEquals(1L, e.stats().underruns)
        assertEquals(30.0, e.stats().targetMs)

        val e2 = engine(target = 20)
        for (s in 0..3) e2.send(s)
        repeat(12) { e2.next() }
        e2.send(4, marker = true, ts = 100_000) // sender resumed after silence
        assertEquals(0L, e2.stats().underruns)
        assertEquals(20.0, e2.stats().targetMs)
    }

    @Test
    fun `skips ahead after a burst`() {
        val e = engine(target = 40)
        for (s in 0 until 8) e.send(s)
        e.next()
        for (s in 8 until 80) e.send(s) // 360 ms arrive at once
        e.next()
        val s = e.stats()
        assertTrue(s.skipped > 50, "skipped ${s.skipped}")
        assertTrue(s.bufferMs <= 45, "buffer ${s.bufferMs}")
    }

    /** Sender clock off by [ppm]; returns stats after a minute of playback. */
    private fun simulateDrift(ppm: Double): PlayoutEngine.Stats {
        val e = engine(target = 40)
        var seq = 0
        var sendClock = 0.0
        val packetMs = 5.0 / (1 + ppm / 1e6)
        // Prime the buffer.
        while (sendClock < 40) { e.send(seq++); sendClock += packetMs }
        while (now < 60_000) {
            while (sendClock <= now + 40) { e.send(seq++); sendClock += packetMs }
            e.next()
        }
        return e.stats()
    }

    @Test
    fun `corrects a fast sender clock by dropping frames`() {
        val s = simulateDrift(+300.0)
        assertEquals(0L, s.underruns)
        assertEquals(0L, s.skipped)
        assertTrue(abs(s.bufferMs - s.targetMs) < 5, "buffer ${s.bufferMs} target ${s.targetMs}")
        assertTrue(s.driftPpm in 200.0..400.0, "drift ${s.driftPpm}")
    }

    @Test
    fun `corrects a slow sender clock by duplicating frames`() {
        val s = simulateDrift(-300.0)
        assertEquals(0L, s.underruns)
        assertTrue(abs(s.bufferMs - s.targetMs) < 5, "buffer ${s.bufferMs} target ${s.targetMs}")
        assertTrue(s.driftPpm in -400.0..-200.0, "drift ${s.driftPpm}")
    }
}
