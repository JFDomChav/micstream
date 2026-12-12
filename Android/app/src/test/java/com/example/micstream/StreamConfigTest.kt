package com.example.micstream

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class StreamConfigTest {

    @Test
    fun validate_rejectsBlankIp() {
        assertEquals("Falta la IP del PC.", StreamConfig.validate("", 5004, "pw"))
        assertEquals("Falta la IP del PC.", StreamConfig.validate("   ", 5004, "pw"))
    }

    @Test
    fun validate_rejectsInvalidIp() {
        assertEquals("La IP no parece válida.", StreamConfig.validate("1.2.3", 5004, "pw"))
        assertEquals("La IP no parece válida.", StreamConfig.validate("1.2.3.999", 5004, "pw"))
    }

    @Test
    fun validate_rejectsInvalidPort() {
        assertEquals("El puerto no es válido.", StreamConfig.validate("1.2.3.4", 0, "pw"))
        assertEquals("El puerto no es válido.", StreamConfig.validate("1.2.3.4", -1, "pw"))
        assertEquals("El puerto no es válido.", StreamConfig.validate("1.2.3.4", 70000, "pw"))
    }

    @Test
    fun validate_rejectsEmptyPassword() {
        assertEquals(
            "Falta la contraseña compartida.",
            StreamConfig.validate("1.2.3.4", 5004, ""),
        )
    }

    @Test
    fun validate_acceptsValidConfig() {
        assertNull(StreamConfig.validate("192.168.1.10", 5004, "clave"))
    }

    @Test
    fun preset_resolvesKnownAndMapsLegacyKeys() {
        assertEquals(48000, StreamConfig("x", 5004, "p", "economico").preset.rate)
        assertEquals(Protocol.FORMAT_OPUS, StreamConfig("x", 5004, "p", "economico").preset.format)
        assertEquals(64000, StreamConfig("x", 5004, "p", "economico").preset.bitRate)
        assertEquals(48000, StreamConfig("x", 5004, "p", "equilibrado").preset.rate)
        assertEquals(128000, StreamConfig("x", 5004, "p", "equilibrado").preset.bitRate)
        assertEquals(48000, StreamConfig("x", 5004, "p", "maxima").preset.rate)
        assertEquals(Protocol.FORMAT_PCM16, StreamConfig("x", 5004, "p", "maxima").preset.format)

        // Perfiles antiguos: voz -> económico, música -> máxima, opus -> equilibrado.
        assertEquals("economico", Protocol.normalizePreset("voz"))
        assertEquals("maxima", Protocol.normalizePreset("musica"))
        assertEquals("equilibrado", Protocol.normalizePreset("opus"))
        assertEquals("equilibrado", Protocol.normalizePreset("desconocido"))
    }

    @Test
    fun preset_chunkBytes() {
        // Opus: captura 48 kHz a 10 ms -> 480 muestras -> 960 bytes de PCM al encoder.
        assertEquals(960, StreamConfig("x", 5004, "p", "economico").preset.chunkBytes)
        assertEquals(960, StreamConfig("x", 5004, "p", "equilibrado").preset.chunkBytes)
        // PCM máxima: 48 kHz a 5 ms -> 240 muestras -> 480 bytes por paquete.
        assertEquals(480, StreamConfig("x", 5004, "p", "maxima").preset.chunkBytes)
    }
}
