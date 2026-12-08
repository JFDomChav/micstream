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
    /** Archivo local que se transmite en vez del micrófono (MVP de Drive). */
    val sourcePath: String? = null,
) {
    val preset: Protocol.Preset
        get() = Protocol.PRESETS[presetKey] ?: Protocol.PRESETS.getValue("voz")

    val isFile: Boolean get() = sourcePath != null

    companion object {
        const val MIN_PORT = 1
        const val MAX_PORT = 65535

        /** Devuelve un mensaje de error, o null si la configuración es válida. */
        fun validate(ip: String, port: Int, password: String): String? {
            if (ip.isBlank()) return "Ingresa la IP del PC"
            if (port !in MIN_PORT..MAX_PORT) return "Puerto inválido"
            if (password.isEmpty()) return "Ingresa una contraseña"
            return null
        }
    }
}
