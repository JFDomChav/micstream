package com.example.micstream

import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * Construye paquetes cifrados con AES-GCM (tag de 128 bits). La cabecera se usa
 * como associated data, igual que en el receptor de PC.
 */
object PacketBuilder {

    fun build(
        key: ByteArray,
        nonce: ByteArray,
        seq: Long,
        sampleRate: Int,
        channels: Int,
        payload: ByteArray,
    ): ByteArray {
        require(nonce.size == Protocol.NONCE_SIZE) { "nonce debe tener ${Protocol.NONCE_SIZE} bytes" }

        val header = ByteArray(Protocol.HEADER_SIZE)
        header[0] = Protocol.MAGIC_1
        header[1] = Protocol.MAGIC_2
        header[2] = Protocol.VERSION.toByte()
        header[3] = Protocol.CIPHER_AES_GCM.toByte()
        header[4] = Protocol.FORMAT_PCM16.toByte()
        header[5] = channels.toByte()
        writeUInt32(header, 6, sampleRate.toLong())
        writeUInt32(header, 10, seq)

        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(
            Cipher.ENCRYPT_MODE,
            SecretKeySpec(key, "AES"),
            GCMParameterSpec(128, nonce),
        )
        cipher.updateAAD(header)
        val ciphertext = cipher.doFinal(payload)

        val packet = ByteArray(Protocol.HEADER_SIZE + nonce.size + ciphertext.size)
        System.arraycopy(header, 0, packet, 0, header.size)
        System.arraycopy(nonce, 0, packet, header.size, nonce.size)
        System.arraycopy(ciphertext, 0, packet, header.size + nonce.size, ciphertext.size)
        return packet
    }

    private fun writeUInt32(dst: ByteArray, off: Int, value: Long) {
        dst[off] = (value ushr 24).toByte()
        dst[off + 1] = (value ushr 16).toByte()
        dst[off + 2] = (value ushr 8).toByte()
        dst[off + 3] = value.toByte()
    }

    private fun writeUInt16(dst: ByteArray, off: Int, value: Int) {
        dst[off] = (value ushr 8).toByte()
        dst[off + 1] = value.toByte()
    }

    /**
     * Construye un paquete v2 (cabecera compacta, nonce derivado de session+seq).
     * Igual que `build_packet_v2` en el receptor de PC.
     */
    fun buildV2(
        key: ByteArray,
        session: Int,
        seq: Long,
        sampleRate: Int,
        format: Int,
        sentMs: Long,
        fbPort: Int,
        payload: ByteArray,
    ): ByteArray {
        val header = ByteArray(Protocol.HEADER_V2_SIZE)
        header[0] = Protocol.MAGIC_1
        header[1] = Protocol.VERSION_2.toByte()
        header[2] = format.toByte()
        writeUInt16(header, 3, sampleRate)
        writeUInt32(header, 5, seq)
        writeUInt32(header, 9, session.toLong() and 0xFFFFFFFFL)
        writeUInt64(header, 13, sentMs)
        writeUInt16(header, 21, fbPort)

        val nonce = ByteArray(Protocol.NONCE_SIZE)
        writeUInt32(nonce, 0, session.toLong() and 0xFFFFFFFFL)
        writeUInt32(nonce, 4, seq)
        // nonce[8..11] = 0

        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(
            Cipher.ENCRYPT_MODE,
            SecretKeySpec(key, "AES"),
            GCMParameterSpec(128, nonce),
        )
        cipher.updateAAD(header)
        val ciphertext = cipher.doFinal(payload)

        val packet = ByteArray(Protocol.HEADER_V2_SIZE + ciphertext.size)
        System.arraycopy(header, 0, packet, 0, header.size)
        System.arraycopy(ciphertext, 0, packet, header.size, ciphertext.size)
        return packet
    }

    private fun writeUInt64(dst: ByteArray, off: Int, value: Long) {
        dst[off] = (value ushr 56).toByte()
        dst[off + 1] = (value ushr 48).toByte()
        dst[off + 2] = (value ushr 40).toByte()
        dst[off + 3] = (value ushr 32).toByte()
        dst[off + 4] = (value ushr 24).toByte()
        dst[off + 5] = (value ushr 16).toByte()
        dst[off + 6] = (value ushr 8).toByte()
        dst[off + 7] = value.toByte()
    }
}
