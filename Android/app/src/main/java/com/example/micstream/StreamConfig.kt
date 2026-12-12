package com.example.micstream

/**
 * Configuración de la transmisión. Clase pura (sin dependencias de Android)
 * para poder probarla en JVM.
 */
data class StreamConfig(
    val ip: String,
    val port: Int,
    val password: String,
    val presetKey: String,
) {
    val preset: Protocol.Preset
        get() = Protocol.preset(presetKey)

    companion object {
        const val MIN_PORT = 1
        const val MAX_PORT = 65535

        private val IPV4 = Regex("""^(\d{1,3}\.){3}\d{1,3}$""")

        /** Devuelve un mensaje de error, o null si la configuración es válida. */
        fun validate(ip: String, port: Int, password: String): String? {
            val address = ip.trim()
            if (address.isEmpty()) return "Falta la IP del PC."
            val octets = address.split('.')
            if (!IPV4.matches(address) ||
                octets.any { (it.toIntOrNull() ?: -1) !in 0..255 }
            ) {
                return "La IP no parece válida."
            }
            if (port !in MIN_PORT..MAX_PORT) return "El puerto no es válido."
            if (password.isEmpty()) return "Falta la contraseña compartida."
            return null
        }
    }
}
