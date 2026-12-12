package com.example.micstream

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

object Hex {
    fun fromHex(s: String): ByteArray {
        val clean = s.filter { !it.isWhitespace() }
        require(clean.length % 2 == 0) { "hex inválido" }
        return ByteArray(clean.length / 2) { i ->
            clean.substring(i * 2, i * 2 + 2).toInt(16).toByte()
        }
    }

    fun toHex(b: ByteArray): String = buildString {
        for (byte in b) {
            append("%02x".format(byte.toInt() and 0xFF))
        }
    }
}

class CryptoTest {

    @Test
    fun deriveKey_matches_cross_language_vector() {
        val key = Crypto.deriveKey("testpass")
        assertArrayEquals(
            Hex.fromHex(
                "bae7b0bd0b17ce0683c208e783807844a8b155fcb5e7c857f594576c69852c1d",
            ),
            key,
        )
    }

    @Test
    fun deriveKey_differs_for_other_password() {
        val a = Crypto.deriveKey("uno")
        val b = Crypto.deriveKey("dos")
        assertNotEquals(Hex.toHex(a), Hex.toHex(b))
    }

    @Test
    fun newSession_is_32bit_and_random() {
        val a = Crypto.newSession()
        val b = Crypto.newSession()
        assertNotEquals(a, b)
        // 32 bits sin signo: no debe salirse del rango de un Int no negativo es posible.
        assertTrue(a in Int.MIN_VALUE..Int.MAX_VALUE)
    }
}
