package com.example.micstream

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import kotlin.math.abs

/** Lógica pura del MVP de Drive y del decodificador de archivos. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33])
class DriveClientTest {

    private val installedJson = """
        {
          "installed": {
            "client_id": "123-abc.apps.googleusercontent.com",
            "project_id": "simpleplayer-503019",
            "auth_uri": "https://accounts.google.com/o/oauth2/v2/auth",
            "token_uri": "https://oauth2.googleapis.com/token",
            "client_secret": "SECRETO",
            "redirect_uris": ["http://localhost"]
          }
        }
    """.trimIndent()

    @Test
    fun parse_installed_client_secret() {
        val cfg = OAuthClientConfig.parse(installedJson)
        assertEquals("123-abc.apps.googleusercontent.com", cfg?.clientId)
        assertEquals("SECRETO", cfg?.clientSecret)
        assertEquals("https://oauth2.googleapis.com/token", cfg?.tokenUri)
        assertEquals("https://accounts.google.com/o/oauth2/v2/auth", cfg?.authUri)
    }

    @Test
    fun parse_web_client_also_works() {
        val json = """
            {"web": {"client_id": "w", "client_secret": "s",
                     "auth_uri": "a", "token_uri": "t"}}
        """.trimIndent()
        assertEquals("w", OAuthClientConfig.parse(json)?.clientId)
    }

    @Test
    fun parse_rejects_invalid_documents() {
        assertNull(OAuthClientConfig.parse("no es json"))
        assertNull(OAuthClientConfig.parse("{}"))
        assertNull(OAuthClientConfig.parse("""{"installed":{"client_id":""}}"""))
    }

    @Test
    fun resampler_keeps_the_average_rate() {
        val resampler = LinearResampler(48000, 44100)
        val block = ShortArray(4800) { (it % 1000).toShort() }
        var produced = 0
        repeat(10) { produced += resampler.process(block).size }
        // 48000 muestras de entrada -> ~44100 de salida.
        assertTrue("producidas $produced", abs(produced - 44100) < 60)
    }

    @Test
    fun resampler_upsamples() {
        val resampler = LinearResampler(16000, 48000)
        val block = ShortArray(1600)
        val out = resampler.process(block)
        assertTrue(out.size in 4700..4810)
        assertTrue(out.all { it.toInt() == 0 })
    }

    @Test
    fun shorts_to_bytes_is_little_endian() {
        val bytes = PcmFileSource.shortsToBytes(shortArrayOf(0x0102, -2), 2)
        assertArrayEquals(byteArrayOf(0x02, 0x01, 0xFE.toByte(), 0xFF.toByte()), bytes)
    }

    @Test
    fun audio_names() {
        assertTrue(PcmFileSource.isAudioName("tema.mp3"))
        assertTrue(PcmFileSource.isAudioName("TEMA.FLAC"))
        assertTrue(PcmFileSource.isAudioName("voz.opus"))
        assertFalse(PcmFileSource.isAudioName("portada.jpg"))
        assertFalse(PcmFileSource.isAudioName("sin_extension"))
    }

    @Test
    fun stream_config_carries_the_source() {
        val cfg = StreamConfig("1.2.3.4", 5004, "pw", "musica", "/tmp/a.mp3")
        assertTrue(cfg.isFile)
        assertEquals("/tmp/a.mp3", cfg.sourcePath)
        assertFalse(StreamConfig("1.2.3.4", 5004, "pw", "voz").isFile)
    }
}
