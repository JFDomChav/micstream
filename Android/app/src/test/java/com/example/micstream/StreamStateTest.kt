package com.example.micstream

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class StreamStateTest {

    @Before
    fun reset() {
        StreamState.reset()
    }

    @Test
    fun initial_state_is_idle() {
        assertFalse(StreamState.isStreaming())
        assertEquals(StreamState.State.IDLE, StreamState.state)
    }

    @Test
    fun start_moves_to_starting_then_streaming() {
        StreamState.requestStart(StreamConfig("1.1.1.1", 5004, "pw", "voz"))
        assertEquals(StreamState.State.STARTING, StreamState.state)
        assertTrue(StreamState.isStreaming())
        StreamState.markStarted()
        assertEquals(StreamState.State.STREAMING, StreamState.state)
        assertTrue(StreamState.isStreaming())
    }

    @Test
    fun stop_moves_to_stopping_then_idle() {
        StreamState.requestStart(StreamConfig("1.1.1.1", 5004, "pw", "voz"))
        StreamState.markStarted()
        StreamState.requestStop()
        assertEquals(StreamState.State.STOPPING, StreamState.state)
        StreamState.markIdle()
        assertEquals(StreamState.State.IDLE, StreamState.state)
        assertFalse(StreamState.isStreaming())
        assertEquals(null, StreamState.config)
    }

    @Test
    fun double_start_is_idempotent() {
        StreamState.requestStart(StreamConfig("1.1.1.1", 5004, "pw", "voz"))
        StreamState.markStarted()
        StreamState.requestStart(StreamConfig("2.2.2.2", 5004, "pw", "voz"))
        // Sigue en STREAMING (no vuelve a STARTING) pero la config se actualiza
        assertEquals(StreamState.State.STREAMING, StreamState.state)
        assertEquals("2.2.2.2", StreamState.config?.ip)
    }

    @Test
    fun stop_when_idle_is_noop() {
        StreamState.requestStop()
        assertEquals(StreamState.State.IDLE, StreamState.state)
    }

    @Test
    fun restart_after_stop_pending_is_allowed() {
        // Detener en curso (STOPPING) y volver a iniciar antes de completar
        StreamState.requestStart(StreamConfig("1.1.1.1", 5004, "pw", "voz"))
        StreamState.markStarted()
        StreamState.requestStop()
        assertEquals(StreamState.State.STOPPING, StreamState.state)
        StreamState.requestStart(StreamConfig("3.3.3.3", 5004, "pw", "voz"))
        assertEquals(StreamState.State.STARTING, StreamState.state)
        StreamState.markStarted()
        assertEquals(StreamState.State.STREAMING, StreamState.state)
        assertTrue(StreamState.isStreaming())
    }

    @Test
    fun config_is_kept_while_streaming() {
        StreamState.requestStart(StreamConfig("10.0.0.5", 7000, "clave", "musica"))
        StreamState.markStarted()
        assertEquals("10.0.0.5", StreamState.config?.ip)
        assertEquals(7000, StreamState.config?.port)
    }

    @Test
    fun listeners_are_notified_on_transitions() {
        var count = 0
        val listener: () -> Unit = { count++ }
        StreamState.addListener(listener)
        try {
            StreamState.requestStart(StreamConfig("1.1.1.1", 5004, "pw", "voz"))
            assertEquals(1, count)  // STARTING
            StreamState.markStarted()
            assertEquals(2, count)  // STREAMING
            StreamState.requestStop()
            assertEquals(3, count)  // STOPPING
            StreamState.markIdle()
            assertEquals(4, count)  // IDLE
            // Un no-op no notifica.
            StreamState.requestStop()
            assertEquals(4, count)
        } finally {
            StreamState.removeListener(listener)
        }
    }

    @Test
    fun removed_listener_is_not_notified() {
        var count = 0
        val listener: () -> Unit = { count++ }
        StreamState.addListener(listener)
        StreamState.requestStart(StreamConfig("1.1.1.1", 5004, "pw", "voz"))
        val afterAdd = count
        StreamState.removeListener(listener)
        StreamState.markStarted()
        assertEquals(afterAdd, count)
    }
}
