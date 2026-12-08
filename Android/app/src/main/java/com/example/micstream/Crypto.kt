package com.example.micstream

import java.security.SecureRandom
import javax.crypto.SecretKeyFactory
import javax.crypto.spec.PBEKeySpec

/**
 * Derivación de clave y nonces. La derivación PBKDF2-HMAC-SHA256 debe coincidir
 * exactamente con PC/mp_protocol.py.
 */
object Crypto {
    private val secureRandom = SecureRandom()

    fun deriveKey(password: String): ByteArray {
        val spec = PBEKeySpec(
            password.toCharArray(),
            Protocol.PBKDF2_SALT,
            Protocol.PBKDF2_ITERATIONS,
            256,
        )
        val factory = SecretKeyFactory.getInstance("PBKDF2WithHmacSHA256")
        return factory.generateSecret(spec).encoded
    }

    fun newNonce(): ByteArray {
        val nonce = ByteArray(Protocol.NONCE_SIZE)
        secureRandom.nextBytes(nonce)
        return nonce
    }

    /** Session id aleatorio de 32 bits para el protocolo v2 (nonce derivado). */
    fun newSession(): Int {
        val b = ByteArray(4)
        secureRandom.nextBytes(b)
        return ((b[0].toInt() and 0xFF) shl 24) or
            ((b[1].toInt() and 0xFF) shl 16) or
            ((b[2].toInt() and 0xFF) shl 8) or
            (b[3].toInt() and 0xFF)
    }
}
