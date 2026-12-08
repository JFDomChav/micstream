package com.example.micstream

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class StreamConfigTest {

    @Test
    fun validate_rejectsBlankIp() {
        assertEquals("Ingresa la IP del PC", StreamConfig.validate("", 5004, "pw"))
        assertEquals("Ingresa la IP del PC", StreamConfig.validate("   ", 5004, "pw"))
    }

    @Test
    fun validate_rejectsInvalidPort() {
        assertEquals("Puerto inválido", StreamConfig.validate("1.2.3.4", 0, "pw"))
        assertEquals("Puerto inválido", StreamConfig.validate("1.2.3.4", -1, "pw"))
        assertEquals("Puerto inválido", StreamConfig.validate("1.2.3.4", 70000, "pw"))
    }

    @Test
    fun validate_rejectsEmptyPassword() {
        assertEquals("Ingresa una contraseña", StreamConfig.validate("1.2.3.4", 5004, ""))
    }

    @Test
    fun validate_acceptsValidConfig() {
        assertNull(StreamConfig.validate("192.168.1.10", 5004, "clave"))
    }

    @Test
    fun preset_resolvesKnownAndFallsBack() {
        assertEquals(16000, StreamConfig("x", 5004, "p", "voz").preset.rate)
        assertEquals(44100, StreamConfig("x", 5004, "p", "musica").preset.rate)
        assertEquals(48000, StreamConfig("x", 5004, "p", "opus").preset.rate)
        assertEquals(Protocol.FORMAT_OPUS, StreamConfig("x", 5004, "p", "opus").preset.format)
        assertEquals(16000, StreamConfig("x", 5004, "p", "desconocido").preset.rate)
    }

    @Test
    fun preset_chunkBytes() {
        assertEquals(640, StreamConfig("x", 5004, "p", "voz").preset.chunkBytes)
        // Música: 44.1 kHz a 5 ms -> 220 muestras -> 440 bytes.
        assertEquals(220 * 2, StreamConfig("x", 5004, "p", "musica").preset.chunkBytes)
        // Opus: captura 48 kHz a 10 ms -> 480 muestras -> 960 bytes de PCM al encoder.
        assertEquals(480 * 2, StreamConfig("x", 5004, "p", "opus").preset.chunkBytes)
    }
}
