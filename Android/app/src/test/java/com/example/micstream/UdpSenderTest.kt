package com.example.micstream

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class UdpSenderTest {

    private fun feedback(lossBp: Int, echoSeq: Int): ByteArray {
        val magic = "MSFB".toByteArray()
        return byteArrayOf(
            magic[0], magic[1], magic[2], magic[3],
            ((lossBp ushr 24) and 0xFF).toByte(),
            ((lossBp ushr 16) and 0xFF).toByte(),
            ((lossBp ushr 8) and 0xFF).toByte(),
            (lossBp and 0xFF).toByte(),
            ((echoSeq ushr 24) and 0xFF).toByte(),
            ((echoSeq ushr 16) and 0xFF).toByte(),
            ((echoSeq ushr 8) and 0xFF).toByte(),
            (echoSeq and 0xFF).toByte(),
        )
    }

    @Test
    fun parseFeedback_roundtrip() {
        for (bp in intArrayOf(0, 1, 200, 5000, 10000)) {
            val data = feedback(bp, 0xDEADBEEF.toInt())
            val f = UdpSender.parseFeedback(data, data.size)
            assertNotNull(f)
            assertEquals(bp, f!!.lossBp)
            assertEquals(0xDEADBEEF.toInt(), f.echoSeq)
        }
    }

    @Test
    fun parseFeedback_rejects_invalid() {
        val bad = byteArrayOf(1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0, 0)
        assertNull(UdpSender.parseFeedback(bad, bad.size))
        assertNull(UdpSender.parseFeedback(byteArrayOf(0x4D, 0x50), 2))
        assertNull(UdpSender.parseFeedback(ByteArray(0), 0))
        // Magic correcto pero tamaño insuficiente.
        val short = "MSFB".toByteArray()
        assertNull(UdpSender.parseFeedback(short, short.size))
    }

    @Test
    fun duplication_decision_matches_threshold() {
        val below = UdpSender.parseFeedback(feedback(199, 0), 12)!!
        val at = UdpSender.parseFeedback(feedback(200, 0), 12)!!
        val above = UdpSender.parseFeedback(feedback(201, 0), 12)!!
        assertTrue(below.lossBp < UdpSender.DUPLICATE_THRESHOLD_BP)
        assertTrue(at.lossBp >= UdpSender.DUPLICATE_THRESHOLD_BP)
        assertTrue(above.lossBp >= UdpSender.DUPLICATE_THRESHOLD_BP)
        assertFalse(below.lossBp >= UdpSender.DUPLICATE_THRESHOLD_BP)
        assertTrue(at.lossBp >= UdpSender.DUPLICATE_THRESHOLD_BP)
    }
}
