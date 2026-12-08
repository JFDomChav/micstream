package com.example.micstream

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.net.Uri
import android.util.Base64
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.ServerSocket
import java.net.URL
import java.net.URLEncoder
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Locale

/**
 * Cliente mínimo de Google Drive para el MVP de pruebas de transmisión.
 *
 * Autenticación: OAuth 2.0 con el **mismo `client_secret_*.json`** que usa
 * SimplePlayer (cliente de escritorio, tipo "installed"). En Android se usa el
 * redirect de loopback (RFC 8252): la app abre un `ServerSocket` en
 * 127.0.0.1 y el navegador vuelve ahí con el `code`. No hace falta crear otro
 * cliente en Google Cloud ni compilar el Client ID dentro de la app.
 *
 * Alcance: `drive.readonly` (solo lectura). Con el proyecto en modo "Testing"
 * y tu cuenta como usuario de prueba no requiere verificación.
 *
 * El token se guarda en SharedPreferences (texto plano). Es un MVP local: no
 * se sube a ningún sitio, pero cualquiera con acceso root al teléfono podría
 * leerlo.
 */

data class OAuthClientConfig(
    val clientId: String,
    val clientSecret: String,
    val authUri: String,
    val tokenUri: String,
) {
    companion object {
        const val SCOPE = "https://www.googleapis.com/auth/drive.readonly"

        /** Acepta el JSON de un cliente "installed" (escritorio) o "web". */
        fun parse(json: String): OAuthClientConfig? {
            return try {
                val root = JSONObject(json)
                val node = root.optJSONObject("installed") ?: root.optJSONObject("web")
                    ?: return null
                val id = node.optString("client_id", "")
                val secret = node.optString("client_secret", "")
                if (id.isBlank() || secret.isBlank()) return null
                OAuthClientConfig(
                    clientId = id,
                    clientSecret = secret,
                    authUri = node.optString(
                        "auth_uri", "https://accounts.google.com/o/oauth2/v2/auth",
                    ),
                    tokenUri = node.optString(
                        "token_uri", "https://oauth2.googleapis.com/token",
                    ),
                )
            } catch (_: Exception) {
                null
            }
        }
    }
}

data class DriveTokens(
    val access: String,
    val refresh: String?,
    val expiresAtMs: Long,
)

/** Persistencia local del cliente OAuth y de los tokens. */
class DriveStore(context: Context) {
    private val prefs: SharedPreferences =
        context.getSharedPreferences("micstream_drive", Context.MODE_PRIVATE)

    var clientJson: String?
        get() = prefs.getString("client_json", null)
        set(value) = prefs.edit().putString("client_json", value).apply()

    var accessToken: String?
        get() = prefs.getString("access_token", null)
        set(value) = prefs.edit().putString("access_token", value).apply()

    var refreshToken: String?
        get() = prefs.getString("refresh_token", null)
        set(value) = prefs.edit().putString("refresh_token", value).apply()

    var expiresAtMs: Long
        get() = prefs.getLong("expires_at", 0L)
        set(value) = prefs.edit().putLong("expires_at", value).apply()

    fun config(): OAuthClientConfig? =
        clientJson?.let { OAuthClientConfig.parse(it) }

    fun hasSession(): Boolean = refreshToken != null && config() != null

    fun saveTokens(tokens: DriveTokens) {
        accessToken = tokens.access
        expiresAtMs = tokens.expiresAtMs
        if (tokens.refresh != null) refreshToken = tokens.refresh
    }

    fun clearSession() {
        prefs.edit()
            .remove("access_token")
            .remove("refresh_token")
            .remove("expires_at")
            .apply()
    }
}

data class DriveItem(
    val id: String,
    val name: String,
    val isFolder: Boolean,
    val size: Long,
)

/** Llamadas REST a Drive (listing, descarga y refresco del token). */
class DriveApi(private val store: DriveStore) {

    fun list(parentId: String): List<DriveItem> {
        val out = mutableListOf<DriveItem>()
        var pageToken: String? = null
        do {
            val query = "'$parentId' in parents and trashed = false"
            val url = buildString {
                append("https://www.googleapis.com/drive/v3/files")
                append("?q=").append(enc(query))
                append("&fields=").append(enc("nextPageToken,files(id,name,mimeType,size)"))
                append("&pageSize=1000")
                append("&orderBy=").append(enc("folder,name"))
                append("&supportsAllDrives=true")
                append("&includeItemsFromAllDrives=true")
                if (pageToken != null) append("&pageToken=").append(enc(pageToken!!))
            }
            val root = JSONObject(get(url, accessToken()))
            val files = root.optJSONArray("files") ?: break
            for (i in 0 until files.length()) {
                val f = files.getJSONObject(i)
                val mime = f.optString("mimeType", "")
                val name = f.optString("name", "(sin nombre)")
                val folder = mime == "application/vnd.google-apps.folder"
                if (!folder) {
                    // Se listan solo audios descargables (los Docs de Google no
                    // tienen binario que descargar).
                    val isAudio = mime.startsWith("audio/") ||
                        PcmFileSource.isAudioName(name)
                    if (!isAudio) continue
                }
                out.add(
                    DriveItem(
                        id = f.getString("id"),
                        name = name,
                        isFolder = folder,
                        size = f.optString("size", "0").toLongOrNull() ?: 0L,
                    )
                )
            }
            pageToken = root.optString("nextPageToken", "").ifBlank { null }
        } while (pageToken != null)
        return out
    }

    /** Descarga el archivo a `dest` avisando del progreso (bytes, total). */
    fun download(fileId: String, dest: File, onProgress: (Long, Long) -> Unit) {
        val url = "https://www.googleapis.com/drive/v3/files/$fileId?alt=media"
        val conn = open(url, accessToken())
        try {
            val code = conn.responseCode
            if (code !in 200..299) {
                throw IOException("HTTP $code: ${conn.errorStream?.readerText()?.take(300)}")
            }
            val total = conn.contentLengthLong
            dest.parentFile?.mkdirs()
            var done = 0L
            conn.inputStream.use { input ->
                dest.outputStream().use { output ->
                    val buf = ByteArray(64 * 1024)
                    while (true) {
                        val n = input.read(buf)
                        if (n < 0) break
                        output.write(buf, 0, n)
                        done += n
                        onProgress(done, total)
                    }
                }
            }
            if (dest.length() == 0L) throw IOException("descarga vacía")
        } finally {
            conn.disconnect()
        }
    }

    /** Token válido, refrescándolo si caducó (o si no hay). */
    fun accessToken(): String {
        val now = System.currentTimeMillis()
        val cached = store.accessToken
        if (!cached.isNullOrBlank() && now < store.expiresAtMs - 60_000) {
            return cached
        }
        val cfg = store.config() ?: throw IOException("Falta el client_secret JSON")
        val refresh = store.refreshToken ?: throw IOException("Sin sesión de Drive")
        val body = postForm(
            cfg.tokenUri,
            linkedMapOf(
                "client_id" to cfg.clientId,
                "client_secret" to cfg.clientSecret,
                "refresh_token" to refresh,
                "grant_type" to "refresh_token",
            ),
        )
        val obj = JSONObject(body)
        val token = obj.getString("access_token")
        val expires = obj.optLong("expires_in", 3600L)
        store.saveTokens(
            DriveTokens(token, refresh, now + expires * 1000L)
        )
        return token
    }

    private fun open(url: String, token: String?): HttpURLConnection {
        val conn = URL(url).openConnection() as HttpURLConnection
        conn.connectTimeout = 15_000
        conn.readTimeout = 30_000
        conn.instanceFollowRedirects = true
        conn.setRequestProperty("Accept-Encoding", "identity")
        if (token != null) conn.setRequestProperty("Authorization", "Bearer $token")
        return conn
    }

    private fun get(url: String, token: String?): String {
        val conn = open(url, token)
        try {
            val code = conn.responseCode
            if (code !in 200..299) {
                throw IOException("HTTP $code: ${conn.errorStream?.readerText()?.take(300)}")
            }
            return conn.inputStream.bufferedReader().readText()
        } finally {
            conn.disconnect()
        }
    }
}

/** Flujo OAuth con redirect de loopback (127.0.0.1) y PKCE. */
object DriveAuth {

    fun authorize(
        activity: Activity,
        cfg: OAuthClientConfig,
        onSuccess: (DriveTokens) -> Unit,
        onError: (Exception) -> Unit,
    ) {
        Thread({
            var server: ServerSocket? = null
            try {
                val srv = ServerSocket(0, 1, InetAddress.getByName("127.0.0.1"))
                server = srv
                val port = srv.localPort
                val redirect = "http://127.0.0.1:$port"
                val verifier = randomVerifier()
                val challenge = sha256Base64Url(verifier)
                val url = Uri.parse(cfg.authUri).buildUpon()
                    .appendQueryParameter("client_id", cfg.clientId)
                    .appendQueryParameter("redirect_uri", redirect)
                    .appendQueryParameter("response_type", "code")
                    .appendQueryParameter("scope", OAuthClientConfig.SCOPE)
                    .appendQueryParameter("access_type", "offline")
                    .appendQueryParameter("prompt", "consent")
                    .appendQueryParameter("code_challenge", challenge)
                    .appendQueryParameter("code_challenge_method", "S256")
                    .build()
                    .toString()

                activity.runOnUiThread {
                    activity.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
                }

                srv.soTimeout = 180_000  // 3 min para completar el login
                val socket = srv.accept()
                var authCode: String? = null
                var authError: String? = null
                socket.use { s ->
                    val reader = s.getInputStream().bufferedReader()
                    val requestLine = reader.readLine() ?: ""
                    while (true) {
                        val line = reader.readLine() ?: break
                        if (line.isEmpty()) break
                    }
                    val target = requestLine.split(' ').getOrNull(1) ?: "/"
                    val back = Uri.parse("http://127.0.0.1$target")
                    authCode = back.getQueryParameter("code")
                    authError = back.getQueryParameter("error")
                    val ok = authCode != null
                    val html = if (ok) OK_HTML else ERR_HTML
                    val body = html.toByteArray()
                    val out = s.getOutputStream()
                    out.write(
                        ("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n" +
                            "Content-Length: ${body.size}\r\nConnection: close\r\n\r\n")
                            .toByteArray()
                    )
                    out.write(body)
                    out.flush()
                }
                val codeValue = authCode
                if (codeValue == null) {
                    throw IOException("Autorización cancelada (${authError ?: "sin código"})")
                }
                val tokens = exchange(cfg, redirect, codeValue, verifier)
                activity.runOnUiThread { onSuccess(tokens) }
            } catch (e: Exception) {
                activity.runOnUiThread { onError(e) }
            } finally {
                try {
                    server?.close()
                } catch (_: Exception) {
                }
            }
        }, "DriveAuth").start()
    }

    private fun exchange(
        cfg: OAuthClientConfig,
        redirect: String,
        code: String,
        verifier: String,
    ): DriveTokens {
        val body = postForm(
            cfg.tokenUri,
            linkedMapOf(
                "code" to code,
                "client_id" to cfg.clientId,
                "client_secret" to cfg.clientSecret,
                "redirect_uri" to redirect,
                "grant_type" to "authorization_code",
                "code_verifier" to verifier,
            ),
        )
        val obj = JSONObject(body)
        return DriveTokens(
            access = obj.getString("access_token"),
            refresh = obj.optString("refresh_token", "").ifBlank { null },
            expiresAtMs = System.currentTimeMillis() +
                obj.optLong("expires_in", 3600L) * 1000L,
        )
    }

    private fun randomVerifier(): String {
        val bytes = ByteArray(32)
        SecureRandom().nextBytes(bytes)
        return Base64.encodeToString(
            bytes, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING,
        )
    }

    private fun sha256Base64Url(text: String): String {
        val digest = MessageDigest.getInstance("SHA-256")
            .digest(text.toByteArray(Charsets.US_ASCII))
        return Base64.encodeToString(
            digest, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING,
        )
    }

    private val OK_HTML = """
        <html><body style="font-family:sans-serif;padding:2em">
        <h2>MicStream conectado</h2>
        <p>Ya puedes cerrar esta pestaña y volver a la aplicación.</p>
        </body></html>
    """.trimIndent()

    private val ERR_HTML = """
        <html><body style="font-family:sans-serif;padding:2em">
        <h2>No se pudo conectar</h2>
        <p>Vuelve a la aplicación para ver el error.</p>
        </body></html>
    """.trimIndent()
}

// --- HTTP comunes ---

internal fun enc(value: String): String =
    URLEncoder.encode(value, "UTF-8")

internal fun postForm(url: String, fields: Map<String, String>): String {
    val data = fields.entries.joinToString("&") {
        enc(it.key) + "=" + enc(it.value)
    }.toByteArray()
    val conn = URL(url).openConnection() as HttpURLConnection
    try {
        conn.requestMethod = "POST"
        conn.doOutput = true
        conn.connectTimeout = 15_000
        conn.readTimeout = 30_000
        conn.setRequestProperty("Content-Type", "application/x-www-form-urlencoded")
        conn.outputStream.use { it.write(data) }
        val code = conn.responseCode
        val stream = if (code in 200..299) conn.inputStream else conn.errorStream
        val text = stream?.bufferedReader()?.readText() ?: ""
        if (code !in 200..299) {
            throw IOException("HTTP $code: ${text.take(300)}")
        }
        return text
    } finally {
        conn.disconnect()
    }
}

internal fun java.io.InputStream.readerText(): String =
    bufferedReader().use { it.readText() }

/** Nombre legible de un tamaño (KB/MB/GB). */
fun formatSize(bytes: Long): String {
    if (bytes <= 0) return "?"
    val mb = bytes / (1024.0 * 1024.0)
    return if (mb >= 1.0) String.format(Locale.US, "%.1f MB", mb)
    else String.format(Locale.US, "%.0f KB", bytes / 1024.0)
}
