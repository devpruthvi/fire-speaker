package io.github.nvpr.firespeaker.core.jitter

/**
 * Stores RTP payloads by extended sequence number in a fixed ring of
 * pre-allocated slots, so packets can arrive in any order without allocation.
 * Not thread-safe; [PlayoutEngine] guards it.
 */
class JitterBuffer(val capacity: Int = 128, val maxPayload: Int = 1500) {
    enum class Insert { STORED, DUPLICATE, LATE, TOO_LARGE }

    private val mask = capacity - 1
    private val seqs = LongArray(capacity) { EMPTY }
    private val payloads = Array(capacity) { ByteArray(maxPayload) }
    private val lengths = IntArray(capacity)
    private val markers = BooleanArray(capacity)

    /** Packets with a lower sequence number than this are late. */
    var floor = EMPTY
        private set

    /** Highest sequence number ever stored since the last [clear], or EMPTY. */
    var highest = EMPTY
        private set

    var size = 0
        private set

    init {
        require(capacity > 0 && capacity and mask == 0) { "capacity must be a power of two" }
    }

    fun insert(seq: Long, marker: Boolean, payload: ByteArray, offset: Int, length: Int): Insert {
        if (length > maxPayload) return Insert.TOO_LARGE
        if (floor != EMPTY && seq < floor) return Insert.LATE
        val i = (seq and mask.toLong()).toInt()
        when {
            seqs[i] == seq -> return Insert.DUPLICATE
            seqs[i] == EMPTY -> size++
            // else: overwrite a packet that is a full ring older; it can no longer be played in time.
        }
        seqs[i] = seq
        markers[i] = marker
        lengths[i] = length
        System.arraycopy(payload, offset, payloads[i], 0, length)
        if (seq > highest) highest = seq
        return Insert.STORED
    }

    fun has(seq: Long) = seqs[(seq and mask.toLong()).toInt()] == seq

    fun payload(seq: Long): ByteArray = payloads[(seq and mask.toLong()).toInt()]

    fun length(seq: Long): Int = lengths[(seq and mask.toLong()).toInt()]

    fun marker(seq: Long): Boolean = markers[(seq and mask.toLong()).toInt()]

    /** Removes [seq] (if present) and marks everything below `seq + 1` as late. */
    fun consume(seq: Long) {
        val i = (seq and mask.toLong()).toInt()
        if (seqs[i] == seq) {
            seqs[i] = EMPTY
            size--
        }
        floor = seq + 1
    }

    /** Lowest stored sequence number, or EMPTY. */
    fun lowest(): Long {
        var low = EMPTY
        for (s in seqs) if (s != EMPTY && (low == EMPTY || s < low)) low = s
        return low
    }

    /** Drops every packet below [seq]. */
    fun dropBelow(seq: Long) {
        for (i in seqs.indices) {
            if (seqs[i] != EMPTY && seqs[i] < seq) {
                seqs[i] = EMPTY
                size--
            }
        }
        if (floor == EMPTY || seq > floor) floor = seq
    }

    fun clear() {
        seqs.fill(EMPTY)
        size = 0
        floor = EMPTY
        highest = EMPTY
    }

    companion object {
        const val EMPTY = -1L
    }
}
