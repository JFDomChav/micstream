package com.example.micstream

/**
 * Constantes del protocolo de paquetes UDP, espejo exacto del receptor de PC.
 *
 * Cabecera v1 (big-endian): magic(2) version(1) cipher(1) format(1) channels(1)
 * sample_rate(4) seq(4) nonce(12) ciphertext+tag(16).
 *
 * Cabecera v2 (compacta): magic(1) version(1) format(1) sample_rate(2) seq(4)
 * session(4) sent_ms(8) fb_port(2). El nonce (12 B) se deriva como
 * session(4) || seq(4) || 0x00000000 y NO se transmite; la cabecera es el
 * associated data de AES-GCM.
 */
object Protocol {
    const val VERSION: Int = 1
    const val VERSION_2: Int = 2
    const val CIPHER_AES_GCM: Int = 0
    const val FORMAT_PCM16: Int = 0
    const val FORMAT_OPUS: Int = 1

    const val MAGIC_1: Byte = 0x4D
    const val MAGIC_2: Byte = 0x50

    const val HEADER_SIZE: Int = 14
    const val HEADER_V2_SIZE: Int = 23
    const val NONCE_SIZE: Int = 12
    const val TAG_SIZE: Int = 16

    const val PBKDF2_ITERATIONS: Int = 100_000
    val PBKDF2_SALT: ByteArray = "mic-stream-v1".toByteArray(Charsets.UTF_8)

    data class Preset(
        val rate: Int,
        val channels: Int,
        val chunkMs: Int,
        val format: Int = Protocol.FORMAT_PCM16,
        val bitRate: Int = 0,
        val frameMs: Int = 0,
    ) {
        val chunkSamples: Int get() = rate * chunkMs / 1000
        val chunkBytes: Int get() = chunkSamples * 2
        val isOpus: Boolean get() = format == FORMAT_OPUS
    }

    /** Nivel de calidad tal y como se muestra en la UI. */
    data class Quality(
        val key: String,
        val name: String,
        val codec: String,
        val rateLabel: String,
        val kbps: Int,
        val bytes: String,
        val description: String,
    )

    /**
     * Propuesta A: la calidad y el ancho de banda suben juntos.
     * Económico 64 kbps Opus · Equilibrado 128 kbps Opus · Máxima 768 kbps PCM.
     */
    val PRESETS: Map<String, Preset> = mapOf(
        "economico" to Preset(
            rate = 48000, channels = 1, chunkMs = 10,
            format = FORMAT_OPUS, bitRate = 64_000, frameMs = 20,
        ),
        "equilibrado" to Preset(
            rate = 48000, channels = 1, chunkMs = 10,
            format = FORMAT_OPUS, bitRate = 128_000, frameMs = 20,
        ),
        "maxima" to Preset(
            rate = 48000, channels = 1, chunkMs = 5,
        ),
    )

    val QUALITIES: List<Quality> = listOf(
        Quality(
            key = "economico",
            name = "Económico",
            codec = "Opus",
            rateLabel = "48 kHz",
            kbps = 64,
            bytes = "8 kB/s",
            description = "Voz clara y música aceptable con el mínimo de datos.",
        ),
        Quality(
            key = "equilibrado",
            name = "Equilibrado",
            codec = "Opus",
            rateLabel = "48 kHz",
            kbps = 128,
            bytes = "16 kB/s",
            description = "La mejor relación calidad/datos para voz y música.",
        ),
        Quality(
            key = "maxima",
            name = "Máxima",
            codec = "PCM",
            rateLabel = "48 kHz",
            kbps = 768,
            bytes = "96 kB/s",
            description = "Sin compresión; máxima fidelidad en red local.",
        ),
    )

    /** Mapea claves antiguas (`voz`, `musica`, `opus`) a los niveles nuevos. */
    fun normalizePreset(key: String): String = when (key) {
        "economico", "equilibrado", "maxima" -> key
        "voz" -> "economico"
        "musica" -> "maxima"
        "opus" -> "equilibrado"
        else -> "equilibrado"
    }

    fun preset(key: String): Preset = PRESETS.getValue(normalizePreset(key))

    fun quality(key: String): Quality {
        val normalized = normalizePreset(key)
        return QUALITIES.first { it.key == normalized }
    }
}
