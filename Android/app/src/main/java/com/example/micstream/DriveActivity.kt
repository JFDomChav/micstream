package com.example.micstream

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.View
import android.widget.ArrayAdapter
import android.widget.Button
import android.widget.ListView
import android.widget.ProgressBar
import android.widget.TextView
import android.widget.Toast
import java.io.File

/**
 * Navegador mínimo de Drive: elegir `client_secret`, conectar y transmitir una
 * canción.
 *
 * La descarga es completa antes de reproducir (MVP). El archivo queda en
 * `cacheDir/drive` y se transmite con el preset "Música" **a la tasa del propio
 * archivo**, de modo que el PC recibe exactamente lo que decodificó el códec.
 */
class DriveActivity : Activity() {

    private lateinit var store: DriveStore
    private lateinit var api: DriveApi
    private lateinit var status: TextView
    private lateinit var pathView: TextView
    private lateinit var listView: ListView
    private lateinit var progress: ProgressBar
    private lateinit var adapter: ArrayAdapter<String>
    private lateinit var pickBtn: Button
    private lateinit var connectBtn: Button

    private data class Folder(val id: String, val name: String)

    private val trail = ArrayDeque<Folder>()
    private val items = mutableListOf<DriveItem>()
    private var loading = false

    private var ip = ""
    private var port = 5004
    private var password = ""

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_drive)

        ip = intent.getStringExtra(EXTRA_IP) ?: ""
        port = intent.getIntExtra(EXTRA_PORT, 5004)
        password = intent.getStringExtra(EXTRA_PASSWORD) ?: ""

        status = findViewById(R.id.driveStatus)
        pathView = findViewById(R.id.drivePath)
        listView = findViewById(R.id.driveList)
        progress = findViewById(R.id.driveProgress)
        pickBtn = findViewById(R.id.pickClientBtn)
        connectBtn = findViewById(R.id.connectBtn)

        store = DriveStore(this)
        api = DriveApi(store)

        adapter = ArrayAdapter(this, android.R.layout.simple_list_item_1, mutableListOf())
        listView.adapter = adapter
        listView.setOnItemClickListener { _, _, position, _ -> onRow(position) }

        pickBtn.setOnClickListener { pickClientJson() }
        connectBtn.setOnClickListener { connect() }
        findViewById<Button>(R.id.disconnectBtn).setOnClickListener {
            store.clearSession()
            updateState()
            toast("Sesión de Drive cerrada")
        }

        updateState()
        if (store.hasSession()) {
            loadFolder(Folder("root", "Mi unidad"), push = true)
        }
    }

    override fun onBackPressed() {
        if (trail.size > 1) {
            trail.removeLast()
            loadFolder(trail.last(), push = false)
        } else {
            super.onBackPressed()
        }
    }

    // --- client_secret ---
    private fun pickClientJson() {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "*/*"
            putExtra(
                Intent.EXTRA_MIME_TYPES,
                arrayOf("application/json", "text/plain", "application/octet-stream"),
            )
        }
        startActivityForResult(intent, REQ_PICK_JSON)
    }

    @Deprecated("API antigua a propósito: la app no usa AndroidX")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != REQ_PICK_JSON || resultCode != RESULT_OK) return
        val uri: Uri = data?.data ?: return
        try {
            val text = contentResolver.openInputStream(uri)
                ?.bufferedReader()?.use { it.readText() }
                ?: throw IllegalStateException("no se pudo leer el archivo")
            val cfg = OAuthClientConfig.parse(text)
            if (cfg == null) {
                toast("El JSON no es un client_secret válido")
                return
            }
            store.clientJson = text
            store.clearSession()  // el cliente cambió: los tokens viejos no sirven
            updateState()
            status.text = "Cliente cargado: ${cfg.clientId.take(28)}…  Pulsa Conectar."
        } catch (e: Exception) {
            status.text = "Error leyendo el JSON: ${e.message}"
        }
    }

    // --- OAuth ---
    private fun connect() {
        val cfg = store.config()
        if (cfg == null) {
            toast("Primero elige el client_secret JSON")
            return
        }
        status.text = "Esperando al navegador… (inicia sesión y vuelve aquí)"
        connectBtn.isEnabled = false
        DriveAuth.authorize(
            this,
            cfg,
            onSuccess = { tokens ->
                store.saveTokens(tokens)
                updateState()
                status.text = "Conectado."
                loadFolder(Folder("root", "Mi unidad"), push = true)
            },
            onError = { e ->
                connectBtn.isEnabled = true
                status.text = "No se pudo conectar: ${e.message}"
            },
        )
    }

    // --- navegación ---
    private fun loadFolder(folder: Folder, push: Boolean) {
        if (loading) return
        if (push && (trail.isEmpty() || trail.last().id != folder.id)) {
            trail.addLast(folder)
        }
        loading = true
        connectBtn.isEnabled = false
        progress.isIndeterminate = true
        progress.visibility = View.VISIBLE
        status.text = "Cargando…"
        Thread {
            try {
                val result = api.list(folder.id)
                runOnUiThread {
                    loading = false
                    progress.visibility = View.GONE
                    connectBtn.isEnabled = store.config() != null
                    status.text = if (result.isEmpty()) "Carpeta vacía." else ""
                    items.clear()
                    items.addAll(result)
                    render()
                }
            } catch (e: Exception) {
                runOnUiThread {
                    loading = false
                    progress.visibility = View.GONE
                    connectBtn.isEnabled = store.config() != null
                    status.text = "Error: ${e.message}"
                    if (e.message?.contains("401") == true) {
                        store.clearSession()
                        updateState()
                    }
                }
            }
        }.start()
    }

    private fun render() {
        adapter.clear()
        val labels = mutableListOf<String>()
        if (trail.size > 1) labels.add("⬆  ..")
        for (item in items) {
            labels.add(
                if (item.isFolder) "📁  ${item.name}"
                else "🎵  ${item.name}    ${formatSize(item.size)}"
            )
        }
        adapter.addAll(labels)
        pathView.text = trail.joinToString(" / ") { it.name }
    }

    private fun onRow(position: Int) {
        if (loading) return
        val offset = if (trail.size > 1) 1 else 0
        if (offset == 1 && position == 0) {
            trail.removeLast()
            loadFolder(trail.last(), push = false)
            return
        }
        val item = items.getOrNull(position - offset) ?: return
        if (item.isFolder) {
            loadFolder(Folder(item.id, item.name), push = true)
        } else {
            downloadAndPlay(item)
        }
    }

    // --- descarga + transmisión ---
    private fun downloadAndPlay(item: DriveItem) {
        if (loading) return
        loading = true
        listView.isEnabled = false
        progress.isIndeterminate = true
        progress.progress = 0
        progress.visibility = View.VISIBLE
        status.text = "Descargando ${item.name}…"
        val context: Context = this
        Thread {
            try {
                val dir = File(cacheDir, "drive").apply { mkdirs() }
                val dest = driveCacheFile(dir, item.id, item.name)
                if (dest.length() <= 0) {
                    api.download(item.id, dest) { done, total ->
                        if (total > 0) {
                            runOnUiThread {
                                progress.isIndeterminate = false
                                progress.progress = ((done * 100) / total).toInt()
                            }
                        }
                    }
                }
                runOnUiThread {
                    progress.visibility = View.GONE
                    status.text = "Transmitiendo ${item.name}"
                    val cfg = StreamConfig(
                        ip, port, password, "musica", dest.absolutePath,
                    )
                    try {
                        startForegroundService(MicStreamService.startIntent(context, cfg))
                        toast("Transmitiendo: ${item.name}")
                        finish()
                    } catch (e: Exception) {
                        loading = false
                        listView.isEnabled = true
                        status.text = "No se pudo iniciar: ${e.message}"
                    }
                }
            } catch (e: Exception) {
                runOnUiThread {
                    loading = false
                    listView.isEnabled = true
                    progress.visibility = View.GONE
                    status.text = "Error al descargar: ${e.message}"
                }
            }
        }.start()
    }

    // --- UI ---
    private fun updateState() {
        val hasClient = store.config() != null
        val hasSession = store.hasSession()
        connectBtn.isEnabled = hasClient && !loading
        status.text = when {
            !hasClient -> "Elige el archivo client_secret_*.json de Google Cloud."
            !hasSession -> "Cliente cargado. Pulsa Conectar para iniciar sesión."
            else -> "Sesión activa."
        }
    }

    private fun toast(message: String) {
        Toast.makeText(this, message, Toast.LENGTH_LONG).show()
    }

    companion object {
        private const val REQ_PICK_JSON = 4101
        private const val EXTRA_IP = "ip"
        private const val EXTRA_PORT = "port"
        private const val EXTRA_PASSWORD = "password"

        fun intent(context: Context, ip: String, port: Int, password: String): Intent =
            Intent(context, DriveActivity::class.java)
                .putExtra(EXTRA_IP, ip)
                .putExtra(EXTRA_PORT, port)
                .putExtra(EXTRA_PASSWORD, password)
    }
}
