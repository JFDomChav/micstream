package com.example.micstream

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SenderStatsTest {

    @Test
    fun recordSend_accumulates_count_avg_max() {
        val s = SenderStats()
        s.recordSend(1000)  // 1 ms
        s.recordSend(500)   // 0.5 ms
        s.recordSend(3000)  // 3 ms
        assertEquals(3, s.sendCount)
        assertEquals(3000, s.sendUsMax)
        assertEquals(1500, s.avgSendUs())  // (1000+500+3000)/3
    }

    @Test
    fun recordSend_zero_is_valid() {
        val s = SenderStats()
        s.recordSend(0)
        assertEquals(1, s.sendCount)
        assertEquals(0, s.avgSendUs())
    }

    @Test
    fun recordFeedback_accumulates_rtt_loss_and_interval() {
        val s = SenderStats()
        s.recordFeedback(1_000_000, 250, 10_000)   // 1000 ms, pérdida 2.5%
        s.recordFeedback(1_050_000, 100, 11_050_000) // llega ~1.05 s después
        assertEquals(2, s.fbCount)
        assertEquals(1_050_000, s.fbRttUsMax)
        assertEquals(1_025_000, s.avgFbRttUs())
        assertEquals(100, s.lastLossBp)  // el último feedback sobrescribe la pérdida
        assertEquals(11_040, s.lastFbIntervalMs)  // 11050000 - 10000 = 11040000 us
    }

    @Test
    fun recordFeedback_zero_rtt_is_ignored_for_average() {
        val s = SenderStats()
        s.recordFeedback(0, 0, 1000)
        s.recordFeedback(2_000_000, 0, 3_000_000)
        assertEquals(2, s.fbCount)
        assertEquals(2_000_000, s.avgFbRttUs())
        assertEquals(2_000_000, s.fbRttUsMax)
    }

    @Test
    fun snapshot_exposes_all_fields() {
        val s = SenderStats()
        s.recordSend(800)
        s.recordFeedback(1_010_000, 150, 1000)
        s.duplicating = true
        val m = s.snapshot()
        assertEquals(1, m["sends"])
        assertEquals(0.8, m["send_avg_ms"] as Double, 1e-9)
        assertEquals(0.8, m["send_max_ms"] as Double, 1e-9)
        assertEquals(1, m["fb_recv"])
        assertEquals(1010.0, m["fb_rtt_avg_ms"] as Double, 1e-9)
        assertEquals(150, m["loss_bp"])
        assertTrue(m["duplicating"] as Boolean)
    }
}
