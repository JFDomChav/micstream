package com.example.micstream

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Test

class PacketBuilderTest {

    private val key = Crypto.deriveKey("testpass")
    private val nonce = byteArrayOf(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11)
    private val payload = ByteArray(640) { i ->
        when (i % 4) {
            0 -> 0x10.toByte()
            1 -> 0x20.toByte()
            2 -> 0x30.toByte()
            else -> 0x40.toByte()
        }
    }

    private val expectedPacket = Hex.fromHex(
        """
        4d500100000100003e8000000007000102030405060708090a0b17c791e694fd90d283e88b78c9
        344a2a9c8bfb5c95f83d31b4b59d83167b3574f0f3ac27c7a944da360ed2527121de0cb7c516d0
        df4d2a997497957460845479745198008bf140a4cb38857ce04bb6124997d3cf005016893c81340
        517f58b5f541b35fe5e64d1a5df7b97a44db31e83e87f8d694d44f09973b37014dc314fc3aa8c4
        29b812fc54c2d01a87342f3e9a5d5abacd626cd78f4541f901d39b219f44157e4322541a8690e7
        f7bdabe75f3495e4c4146dd14e6973f7894238e9bf5030c5c0e250a09eda5a4c1151bd6d2c1463
        9345229765585d9bc93ce34b186ebdf06376957950b68163241624d4dee8314eca0ad31db24379f
        02501f64e2a13d0f3e9107866d714f10a4fdc30b1c779617bb7086597bd2ad2db74721d85e5335d
        17d17ebd5d787df8d88fa41a94a0d2348ea7918c2233c9332ed5c191897d358125b9227ba93c5b
        2f7ad0b40e4f75fc625f056bc59f0cedc929a7baaa36def5d471b8e8d785c32abe19c57d65477b
        fbac2a7e6466629f09f07d5ab331269e9d03b1c9f94e6ee6a49dc9fd8dd4b395009cd3c2ebd832
        d0c11efafdc6359b7c694b50c317e37381c1272b4f1bb29121ce8d9343a7ef1650dd1c625b83075
        8c5f4341ca2f9303ef6b4d1307114c8d444fdadb90deced1af3a817ce62a5aa8632d1dfb4de1ff
        088ccda6e626be33755d290536247b5380ddf803f7c159b42bd17c3321ec26161543d6523c3377
        c7d26afcd82e6df3115b7d7bea110fb29abac04122a2ba9b1edcba7e49b53c87628cb831ba9f80
        729532ea72e7d7298b0ceb2e9b6a0688f5e86ff08c64289f04b225fb871a6b06fad4160900f75f
        1bee659b34fa29f18990e9772238406a8892ca910dcc796d2d7dc9199041a9654c9352b4017750
        2b69d90e82ed976c9971a344d73e096bad
        """.trimIndent(),
    )

    @Test
    fun build_matches_cross_language_vector() {
        val packet = PacketBuilder.build(
            key,
            nonce,
            seq = 7L,
            sampleRate = 16000,
            channels = 1,
            payload = payload,
        )
        assertEquals(Hex.toHex(expectedPacket), Hex.toHex(packet))
        assertEquals(682, packet.size)
    }

    @Test
    fun build_produces_different_output_for_different_payload() {
        val a = PacketBuilder.build(key, nonce, 1L, 16000, 1, ByteArray(320) { 0x01 })
        val b = PacketBuilder.build(key, nonce, 1L, 16000, 1, ByteArray(320) { 0x02 })
        assertNotEquals(Hex.toHex(a), Hex.toHex(b))
    }

    @Test
    fun build_requires_12_byte_nonce() {
        val threw = try {
            PacketBuilder.build(key, ByteArray(4), 0L, 16000, 1, ByteArray(320))
            false
        } catch (e: IllegalArgumentException) {
            true
        }
        assertEquals(true, threw)
    }

    @Test
    fun header_layout_is_correct() {
        val packet = PacketBuilder.build(key, nonce, seq = 7L, sampleRate = 16000, channels = 1, payload = payload)
        assertEquals(0x4D.toByte(), packet[0])
        assertEquals(0x50.toByte(), packet[1])
        assertEquals(1, packet[2].toInt())
        assertEquals(0, packet[3].toInt())
        assertEquals(0, packet[4].toInt())
        assertEquals(1, packet[5].toInt())
        // sampleRate = 16000 -> 0x00003E80
        assertEquals(0x3E, packet[8].toInt() and 0xFF)
        assertEquals(0x80, packet[9].toInt() and 0xFF)
        // seq = 7
        assertEquals(7, packet[13].toInt())
        // nonce presente en 14..25
        assertEquals(11, packet[25].toInt())
    }

    // Vector cross-language v2 (generado con PC/mp_protocol.build_packet_v2).
    private val expectedV2Hex = (
        "4d02003e8000000007010203040000018bcfe568001234" +
            "a0c11df4e1821d383864aab160055fa6c1fde52c4fc57d9c785aded13b4348cbf72fa3" +
            "10b90a7ea6525a2b1e81fabcb225a442a449fdf8246c63c14561b220777f94527f76f6a1" +
            "eaf05c3e33b0412619cde7d20874e592d2dfc2f3b2dfe5c25e2de7320516906510f35362f" +
            "796be1476b92da12970b7572c9cfe884b75bcae7c8e27e801795fd0f533cfa65d3b22e00b" +
            "91e1e963b26fef7e659e968cfadf872c9694a4d0bb5a507fb8f4d8762558c85693e515723" +
            "edf59f60d6728c53fd20a30520ff6798d6311589b4aa0aa160fea67450fe1eb16ceca9b86" +
            "cd8981e397df9779fcbcbb5d0e32351f1a0e2cb986e4e68a965885b5cf5f7162595777635" +
            "86d12d58fcac963549a1c5a706deea9138a153f78b714bed9004e514e5afc70c44e408b79" +
            "233b03a916e66d0ccf05bba37a66c880509845a12ea6cb845e147fb7bdaf2a3ec68220ff1b" +
            "6ea31029507d906e2a335b2c4ed1f34d3438392661cf8402ead2554035ea4c03ae8e04807" +
            "4ebdbcdb6f631d00684ceca4ee7485fbc6b628136b091e6567c1097e5c027a1de82b20817" +
            "98a3434edecc69117eb5c94d1d2c08c0c35891ce79b2a8fc520de03851086380e5c354fb5" +
            "aea06448098fc1cb33e1e1edf13d29ee74318a3cff5d9ef563a47a86deb9ebd6959e5a74e" +
            "87d6c4de96d645fa5f0139325052715514a6e4618c16e097395d7e774ead82dde7a5c9330" +
            "872ff5c9c458f4abf28ff9d97fe4e125fdfac86ed7e4677fc7d56cac24a69e11dba77917f" +
            "3835035944476715f986b243913bbf87ce704b4ef74ccf882cc932ae4d2d4c9bf553f41b6" +
            "23b0934a4b5f54ae6140ea49ba1cf6c4830c34fa33724cf6f35cea5900a008ca3ef20a6d5" +
            "5f01bb07cfa19bb626de3d1f705473d73d600d125051e7c16e62b0c3d948a49585d97518" +
            "29"
        )

    @Test
    fun buildV2_matches_cross_language_vector() {
        val packet = PacketBuilder.buildV2(
            key, session = 0x01020304, seq = 7L,
            sampleRate = 16000, format = Protocol.FORMAT_PCM16,
            sentMs = 1_700_000_000_000L, fbPort = 0x1234, payload = payload,
        )
        assertEquals(expectedV2Hex, Hex.toHex(packet))
        assertEquals(23 + 640 + 16, packet.size)
    }

    @Test
    fun buildV2_header_layout_is_correct() {
        val packet = PacketBuilder.buildV2(
            key, session = 0x01020304, seq = 7L,
            sampleRate = 16000, format = Protocol.FORMAT_PCM16,
            sentMs = 1_700_000_000_000L, fbPort = 0x1234, payload = payload,
        )
        assertEquals(0x4D.toByte(), packet[0])
        assertEquals(2, packet[1].toInt())            // versión 2
        assertEquals(0, packet[2].toInt())            // formato PCM16
        assertEquals(0x3E, packet[3].toInt() and 0xFF) // rate alto 0x3E
        assertEquals(0x80, packet[4].toInt() and 0xFF) // rate bajo 0x80
        assertEquals(0, packet[5].toInt())
        assertEquals(7, packet[8].toInt())            // seq bajo = 7
        assertEquals(1, packet[9].toInt())            // session 0x01
        assertEquals(4, packet[12].toInt())           // session 0x04
        // sent_ms (64-bit) en 13..20 = 0x0000018BCFE56800
        assertEquals(0x00, packet[13].toInt() and 0xFF)
        assertEquals(0x00, packet[14].toInt() and 0xFF)
        assertEquals(0x01, packet[15].toInt() and 0xFF)
        assertEquals(0x8B, packet[16].toInt() and 0xFF)
        assertEquals(0xCF, packet[17].toInt() and 0xFF)
        assertEquals(0xE5, packet[18].toInt() and 0xFF)
        assertEquals(0x68, packet[19].toInt() and 0xFF)
        assertEquals(0x00, packet[20].toInt() and 0xFF)
        // fb_port (uint16) en 21..22 = 0x1234
        assertEquals(0x12, packet[21].toInt() and 0xFF)
        assertEquals(0x34, packet[22].toInt() and 0xFF)
        // No se transmite nonce: los datos empiezan en la cabecera (23 B).
        assertEquals(23 + 640 + 16, packet.size)
    }

    @Test
    fun buildV2_different_payload_differs() {
        val a = PacketBuilder.buildV2(key, 1, 1L, 16000, 0, 123456789L, 0, ByteArray(320) { 0x01 })
        val b = PacketBuilder.buildV2(key, 1, 1L, 16000, 0, 123456789L, 0, ByteArray(320) { 0x02 })
        assertNotEquals(Hex.toHex(a), Hex.toHex(b))
    }
}
