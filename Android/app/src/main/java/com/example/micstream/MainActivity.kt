package com.example.micstream

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.provider.Settings
import android.view.View
import android.view.ViewGroup
import android.widget.AdapterView
import android.widget.ArrayAdapter
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.Spinner
import android.widget.TextView
import android.widget.Toast

class MainActivity : Activity() {

    private lateinit var ipEdit: EditText
    private lateinit var portEdit: EditText
    private lateinit var pwEdit: EditText
    private lateinit var presetSpinner: Spinner
    private lateinit var toggleBtn: Button
    private lateinit var driveBtn: Button
    private lateinit var pauseBtn: Button
    private lateinit var statusText: TextView
    private lateinit var statsText: TextView
    private lateinit var prefs: SharedPreferences

    private lateinit var profileStore: ProfileStore
    private lateinit var profileSpinner: Spinner
    private lateinit var profileAdapter: ArrayAdapter<String>
    private lateinit var saveProfileBtn: Button
    private lateinit var deleteProfileBtn: Button
    private var suppressProfileLoad = false

    private val presetKeys = arrayOf("voz", "musica", "opus")

    /** Observa el estado real de la transmisión (aunque lo cambie el servicio). */
    private val stateListener: () -> Unit = { onStreamStateChanged() }

    private fun onStreamStateChanged() {
        statsHandler.post { refreshUi() }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)
        prefs = getSharedPreferences("micstream", MODE_PRIVATE)

        ipEdit = findViewById(R.id.ipEdit)
        portEdit = findViewById(R.id.portEdit)
        pwEdit = findViewById(R.id.pwEdit)
        presetSpinner = findViewById(R.id.presetSpinner)
        toggleBtn = findViewById(R.id.toggleBtn)
        driveBtn = findViewById(R.id.driveBtn)
        pauseBtn = findViewById(R.id.pauseBtn)
        statusText = findViewById(R.id.statusText)
        statsText = findViewById(R.id.statsText)

        profileStore = ProfileStore(this)
        profileSpinner = findViewById(R.id.profileSpinner)
        saveProfileBtn = findViewById(R.id.saveProfileBtn)
        deleteProfileBtn = findViewById(R.id.deleteProfileBtn)

        presetSpinner.adapter = ArrayAdapter(
            this,
            android.R.layout.simple_spinner_item,
            listOf(
                "Voz (16 kHz, mínima latencia)",
                "Música (44.1 kHz)",
                "Opus (48 kHz, menos datos en red)",
            ),
        ).apply {
            setDropDownViewResource(android.R.layout.simple_spinner_dropdown_item)
        }

        profileAdapter = ArrayAdapter(this, android.R.layout.simple_spinner_item, mutableListOf<String>())
        profileAdapter.setDropDownViewResource(android.R.layout.simple_spinner_dropdown_item)
        profileSpinner.adapter = profileAdapter
        profileSpinner.onItemSelectedListener = object : AdapterView.OnItemSelectedListener {
            override fun onItemSelected(parent: AdapterView<*>?, view: View?, position: Int, id: Long) {
                if (suppressProfileLoad || position <= 0) return
                val name = profileAdapter.getItem(position) ?: return
                val p = profileStore.get(name)
                if (p != null) {
                    ipEdit.setText(p.ip)
                    portEdit.setText(p.port.toString())
                    pwEdit.setText(p.password)
                    presetSpinner.setSelection(presetKeys.indexOf(p.preset).coerceAtLeast(0))
                }
            }

            override fun onNothingSelected(parent: AdapterView<*>?) {}
        }
        saveProfileBtn.setOnClickListener { onSaveProfile() }
        deleteProfileBtn.setOnClickListener { onDeleteProfile() }
        refreshProfiles(select = null)

        toggleBtn.setOnClickListener {
            if (StreamState.isStreaming()) stopStreaming() else requestStart()
        }
        driveBtn.setOnClickListener { openDrive() }
        pauseBtn.setOnClickListener { togglePause() }

        // El botón/estado refleja SIEMPRE el estado real, venga de donde venga.
        StreamState.addListener(stateListener)
        refreshUi()

        maybeRequestBatteryExemption()
    }

    override fun onResume() {
        super.onResume()
        refreshUi()
    }

    override fun onDestroy() {
        StreamState.removeListener(stateListener)
        super.onDestroy()
    }

    private fun requestStart() {
        val missing = requiredPermissions().filter {
            checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED
        }
        if (missing.isNotEmpty()) {
            requestPermissions(missing.toTypedArray(), REQ_PERMISSIONS)
            return
        }
        startStreaming()
    }

    /** Permisos que necesita el servicio (micrófono + notificación). */
    private fun requiredPermissions(): List<String> {
        val permissions = mutableListOf(Manifest.permission.RECORD_AUDIO)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            permissions.add(Manifest.permission.POST_NOTIFICATIONS)
        }
        return permissions
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        val granted = grantResults.isNotEmpty() &&
            grantResults.all { it == PackageManager.PERMISSION_GRANTED }
        if (requestCode == REQ_DRIVE_PERMISSIONS) {
            if (granted) openDrive() else toast("Se necesitan permisos para transmitir")
            return
        }
        if (requestCode != REQ_PERMISSIONS) return
        if (granted) {
            startStreaming()
        } else {
            toast("Se necesitan los permisos de micrófono/notificaciones")
        }
    }

    private fun startStreaming() {
        val ip = ipEdit.text.toString().trim()
        val port = portEdit.text.toString().trim().toIntOrNull() ?: -1
        val password = pwEdit.text.toString()

        val error = StreamConfig.validate(ip, port, password)
        if (error != null) {
            toast(error)
            return
        }
        val config = StreamConfig(ip, port, password, presetKeys[presetSpinner.selectedItemPosition])
        StreamState.requestStart(config)
        try {
            startForegroundService(MicStreamService.startIntent(this, config))
        } catch (e: Exception) {
            StreamState.markIdle()
            toast("No se pudo iniciar: ${e.message}")
            return
        }
        refreshUi()
    }

    private fun stopStreaming() {
        if (StreamState.isStreaming()) {
            StreamState.requestStop()
            startService(MicStreamService.stopIntent(this))
        }
        refreshUi()
    }

    /** Abre el navegador de Drive (solo si no hay una transmisión en curso). */
    private fun openDrive() {
        if (StreamState.isStreaming()) return
        val missing = requiredPermissions().filter {
            checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED
        }
        if (missing.isNotEmpty()) {
            requestPermissions(missing.toTypedArray(), REQ_DRIVE_PERMISSIONS)
            return
        }
        val ip = ipEdit.text.toString().trim()
        val port = portEdit.text.toString().trim().toIntOrNull() ?: -1
        val password = pwEdit.text.toString()
        val error = StreamConfig.validate(ip, port, password)
        if (error != null) {
            toast(error)
            return
        }
        startActivity(DriveActivity.intent(this, ip, port, password))
    }

    private fun togglePause() {
        val pausing = !StreamState.paused
        StreamState.paused = pausing
        pauseBtn.text = if (pausing) "Reanudar" else "Pausar"
        startService(
            if (pausing) MicStreamService.pauseIntent(this)
            else MicStreamService.resumeIntent(this)
        )
    }

    private fun refreshUi() {
        val streaming = StreamState.isStreaming()
        val fromFile = streaming && StreamState.config?.sourcePath != null
        toggleBtn.text = if (streaming) "Detener" else "Iniciar"
        driveBtn.isEnabled = !streaming
        driveBtn.alpha = if (streaming) 0.5f else 1.0f
        pauseBtn.visibility = if (fromFile) View.VISIBLE else View.GONE
        pauseBtn.text = if (StreamState.paused) "Reanudar" else "Pausar"
        if (streaming) {
            statusText.visibility = View.VISIBLE
            statusText.text = if (fromFile) {
                "Transmitiendo música (Drive) en segundo plano"
            } else {
                "Transmitiendo en segundo plano (notificación activa)"
            }
            // Evita apilar el refresco de stats si se notifica varias veces.
            statsHandler.removeCallbacks(statsRunnable)
            statsHandler.post(statsRunnable)
        } else {
            statusText.visibility = View.GONE
            statsText.visibility = View.GONE
            statsHandler.removeCallbacks(statsRunnable)
        }
    }

    private val statsHandler = Handler(Looper.getMainLooper())
    private val statsRunnable = object : Runnable {
        override fun run() {
            updateStats()
            if (StreamState.isStreaming()) {
                statsHandler.postDelayed(this, 1000)
            }
        }
    }

    private fun updateStats() {
        if (StreamState.fileFinished) {
            StreamState.fileFinished = false
            toast("Canción terminada")
            stopStreaming()
            return
        }
        val s = StreamState.senderStats ?: return
        val m = s.snapshot()
        val txt = String.format(
            "Envios: %d | Envio avg/max: %.1f/%.1f ms\n" +
                "Feedback: %d | RTT avg/max: %.0f/%.0f ms | int: %d ms\n" +
                "Perdida: %.1f%% | Duplicando: %s",
            m["sends"], m["send_avg_ms"], m["send_max_ms"],
            m["fb_recv"], m["fb_rtt_avg_ms"], m["fb_rtt_max_ms"], m["fb_interval_ms"],
            (m["loss_bp"] as Int) / 100.0,
            if (m["duplicating"] as Boolean) "si" else "no",
        )
        statsText.text = txt
        statsText.visibility = View.VISIBLE
        pauseBtn.text = if (StreamState.paused) "Reanudar" else "Pausar"
    }

    // --- perfiles ---
    private fun refreshProfiles(select: String?) {
        val profiles = profileStore.list()
        suppressProfileLoad = true
        profileAdapter.clear()
        profileAdapter.add("— Elegir perfil —")
        profileAdapter.addAll(profiles.map { it.name })
        val idx = select?.let { profileAdapter.getPosition(it) } ?: -1
        profileSpinner.setSelection(if (idx > 0) idx else 0)
        suppressProfileLoad = false
    }

    private fun onSaveProfile() {
        val ip = ipEdit.text.toString().trim()
        val port = portEdit.text.toString().trim().toIntOrNull() ?: -1
        val password = pwEdit.text.toString()
        val error = StreamConfig.validate(ip, port, password)
        if (error != null) {
            toast(error)
            return
        }
        showNameDialog { name ->
            val presetKey = presetKeys[presetSpinner.selectedItemPosition]
            profileStore.save(Profile(name, ip, port, password, presetKey))
            refreshProfiles(select = name)
            toast("Perfil '$name' guardado")
        }
    }

    private fun showNameDialog(onOk: (String) -> Unit) {
        val input = EditText(this)
        val container = LinearLayout(this).apply {
            setPadding(32, 24, 32, 8)
            addView(
                input,
                LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                ),
            )
        }
        AlertDialog.Builder(this)
            .setTitle("Guardar perfil")
            .setMessage("Nombre del perfil:")
            .setView(container)
            .setPositiveButton("Guardar") { _, _ ->
                val name = input.text.toString().trim()
                if (name.isNotEmpty()) onOk(name) else toast("Ingresa un nombre")
            }
            .setNegativeButton("Cancelar", null)
            .show()
    }

    private fun onDeleteProfile() {
        val pos = profileSpinner.selectedItemPosition
        if (pos <= 0) {
            toast("Elige un perfil para eliminar")
            return
        }
        val name = profileAdapter.getItem(pos) ?: return
        AlertDialog.Builder(this)
            .setTitle("Eliminar perfil")
            .setMessage("¿Eliminar el perfil '$name'?")
            .setPositiveButton("Eliminar") { _, _ ->
                profileStore.delete(name)
                refreshProfiles(select = null)
            }
            .setNegativeButton("Cancelar", null)
            .show()
    }

    private fun maybeRequestBatteryExemption() {
        val pm = getSystemService(POWER_SERVICE) as PowerManager
        if (pm.isIgnoringBatteryOptimizations(packageName)) return
        if (prefs.getBoolean("battery_dialog_done", false)) return
        prefs.edit().putBoolean("battery_dialog_done", true).apply()

        AlertDialog.Builder(this)
            .setTitle("Funcionamiento con pantalla apagada")
            .setMessage(
                "Para transmitir sin cortes con la pantalla apagada, " +
                    "permite que MicStream ignore la optimización de batería."
            )
            .setPositiveButton("Permitir") { _, _ ->
                try {
                    startActivity(
                        Intent(
                            Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS,
                            Uri.parse("package:$packageName"),
                        )
                    )
                } catch (_: Exception) {
                }
            }
            .setNegativeButton("Ahora no", null)
            .show()
    }

    private fun toast(msg: String) {
        Toast.makeText(this, msg, Toast.LENGTH_LONG).show()
    }

    companion object {
        private const val REQ_PERMISSIONS = 2001
        private const val REQ_DRIVE_PERMISSIONS = 2002
    }
}
