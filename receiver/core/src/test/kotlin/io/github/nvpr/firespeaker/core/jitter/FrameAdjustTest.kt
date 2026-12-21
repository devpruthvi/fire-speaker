package io.github.nvpr.firespeaker.core.jitter

import kotlin.test.Test
import kotlin.test.assertEquals

class FrameAdjustTest {
    @Test
    fun `drop merges the middle frames`() {
        val pcm = shortArrayOf(0, 0, 10, 10, 20, 20, 30, 30)
        assertEquals(3, FrameAdjust.drop(pcm, 4))
        assertEquals(listOf<Short>(0, 0, 15, 15, 30, 30), pcm.take(6))
    }

    @Test
    fun `duplicate inserts an interpolated frame`() {
        val pcm = ShortArray(10)
        shortArrayOf(0, 0, 10, 10, 20, 20, 30, 30).copyInto(pcm)
        assertEquals(5, FrameAdjust.duplicate(pcm, 4))
        assertEquals(listOf<Short>(0, 0, 10, 10, 15, 15, 20, 20, 30, 30), pcm.toList())
    }
}
