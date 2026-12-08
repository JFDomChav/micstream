package com.example.micstream

/**
 * Constantes del protocolo de paquetes UDP, espejo exacto de PC/mp_protocol.py.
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
    }

    val PRESETS: Map<String, Preset> = mapOf(
        "voz" to Preset(rate = 16000, channels = 1, chunkMs = 20),
        "musica" to Preset(rate = 44100, channels = 1, chunkMs = 5),
        "opus" to Preset(
            rate = 48000, channels = 1, chunkMs = 10,
            format = FORMAT_OPUS, bitRate = 128_000, frameMs = 20,
        ),
    )
}
