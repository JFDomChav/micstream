package com.example.micstream

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class OpusEncoderTest {

    @Test
    fun nextFrame_exact_size() {
        val acc = byteArrayOf(1, 2, 3, 4)
        val (frame, rest) = OpusEncoder.nextFrame(acc, 4)
        assertArrayEquals(byteArrayOf(1, 2, 3, 4), frame)
        assertEquals(0, rest.size)
    }

    @Test
    fun nextFrame_splits_and_keeps_remainder() {
        val acc = byteArrayOf(1, 2, 3, 4, 5, 6)
        val (frame, rest) = OpusEncoder.nextFrame(acc, 4)
        assertArrayEquals(byteArrayOf(1, 2, 3, 4), frame)
        assertArrayEquals(byteArrayOf(5, 6), rest)
    }

    @Test
    fun nextFrame_incomplete_returns_null() {
        val acc = byteArrayOf(1, 2, 3)
        val (frame, rest) = OpusEncoder.nextFrame(acc, 4)
        assertNull(frame)
        assertArrayEquals(byteArrayOf(1, 2, 3), rest)
    }

    @Test
    fun nextFrame_empty_returns_null() {
        val (frame, rest) = OpusEncoder.nextFrame(ByteArray(0), 960)
        assertNull(frame)
        assertEquals(0, rest.size)
    }

    @Test
    fun frameBytes_derived_from_config() {
        val enc = OpusEncoder(48000, 1, 128000, 20) { }
        assertEquals(48000 * 2 * 20 / 1000, enc.frameBytes)
        val enc10 = OpusEncoder(48000, 1, 128000, 10) { }
        assertEquals(48000 * 2 * 10 / 1000, enc10.frameBytes)
    }

    @Test
    fun trimBacklog_keeps_all_when_under_limit() {
        val acc = ByteArray(3 * 4)
        assertArrayEquals(acc, OpusEncoder.trimBacklog(acc, 4, 4))
    }

    @Test
    fun trimBacklog_drops_oldest_whole_frames() {
        // 6 frames de 4 bytes, tope 4 -> conserva los 4 últimos.
        val acc = ByteArray(6 * 4) { it.toByte() }
        val out = OpusEncoder.trimBacklog(acc, 4, 4)
        assertEquals(4 * 4, out.size)
        assertArrayEquals(acc.copyOfRange(2 * 4, 6 * 4), out)
    }
}
