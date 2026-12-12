package com.example.micstream

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.graphics.Typeface
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.provider.Settings
import android.text.Editable
import android.text.InputType
import android.text.TextWatcher
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.widget.Button
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageButton
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import java.text.NumberFormat
import java.util.Locale
import kotlin.math.roundToInt

class MainActivity : Activity() {

    private lateinit var ipEdit: EditText
    private lateinit var portEdit: EditText
    private lateinit var pwEdit: EditText
    private lateinit var btnEye: ImageButton

    private lateinit var profileBtn: LinearLayout
    private lateinit var profileName: TextView
    private lateinit var saveProfileBtn: ImageButton
    private lateinit var deleteProfileBtn: ImageButton
    private lateinit var profileHint: TextView
    private lateinit var profileHintIcon: ImageView

    private lateinit var connTarget: TextView
    private lateinit var warnBox: LinearLayout
    private lateinit var warnText: TextView
    private lateinit var lockNote: TextView

    private lateinit var qualityChip: TextView
    private lateinit var qCodec: TextView
    private lateinit var qRate: TextView
    private lateinit var qKbps: TextView
    private lateinit var qBytes: TextView
    private lateinit var qDesc: TextView
    private lateinit var presetButtons: Map<String, LinearLayout>
    private lateinit var presetNames: Map<String, TextView>
    private lateinit var presetKbps: Map<String, TextView>

    private lateinit var statsCard: LinearLayout
    private lateinit var stSends: TextView
    private lateinit var stRtt: TextView
    private lateinit var stLoss: TextView

    private lateinit var batteryCard: LinearLayout
    private lateinit var btnBatteryAllow: Button
    private lateinit var btnBatteryLater: TextView

    private lateinit var liveChip: LinearLayout
    private lateinit var liveDot: View
    private lateinit var liveLabel: TextView
    private lateinit var barDot: View
    private lateinit var barState: TextView
    private lateinit var barDetail: TextView
    private lateinit var toggleBtn: LinearLayout
    private lateinit var toggleIcon: ImageView
    private lateinit var toggleLabel: TextView

    private lateinit var prefs: SharedPreferences
    private lateinit var profileStore: ProfileStore

    private var selectedProfile: String? = null
    private var qualityKey: String = Protocol.normalizePreset("equilibrado")
    private var pwShown = false
    private var batteryDismissed = false
    private var batteryExempt = false

    private val statsHandler = Handler(Looper.getMainLooper())
    private var statsRunning = false

    private val stateListener: () -> Unit = { statsHandler.post { updateUi() } }

    private val statsRunnable = object : Runnable {
        override fun run() {
            if (!StreamState.isStreaming()) {
                statsRunning = false
                return
            }
            updateStats()
            statsHandler.postDelayed(this, 1000)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)
        prefs = getSharedPreferences(PREFS_NAME, MODE_PRIVATE)
        profileStore = ProfileStore(this)

        applyWindowInsets()
        bindViews()
        wireViews()

        restoreLastProfile()
        StreamState.config?.let { cfg ->
            if (StreamState.isStreaming()) showConfig(cfg)
        }

        applyQuality()
        refreshBatteryExempt()
        StreamState.addListener(stateListener)
        updateUi()
    }

    override fun onResume() {
        super.onResume()
        refreshBatteryExempt()
        updateUi()
    }

    override fun onDestroy() {
        StreamState.removeListener(stateListener)
        stopStatsLoop()
        super.onDestroy()
    }

    /** Respeta la barra de estado y la navegación del sistema (edge-to-edge). */
    private fun applyWindowInsets() {
        // Android 15+ fuerza edge-to-edge para targetSdk 35+; en versiones
        // anteriores el DecorView ya ajusta el contenido y añadir los insets
        // otra vez dejaría un doble margen.
        if (Build.VERSION.SDK_INT < 35) return
        val root = findViewById<View>(R.id.mainRoot)
        root.setOnApplyWindowInsetsListener { view, insets ->
            val top: Int
            val bottom: Int
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                val bars = insets.getInsets(
                    WindowInsets.Type.statusBars() or WindowInsets.Type.displayCutout(),
                )
                val nav = insets.getInsets(WindowInsets.Type.navigationBars())
                top = bars.top
                bottom = nav.bottom
            } else {
                @Suppress("DEPRECATION")
                top = insets.systemWindowInsetTop
                @Suppress("DEPRECATION")
                bottom = insets.systemWindowInsetBottom
            }
            view.setPadding(0, top, 0, bottom)
            insets
        }
        root.requestApplyInsets()
    }

    private fun bindViews() {
        ipEdit = findViewById(R.id.ipEdit)
        portEdit = findViewById(R.id.portEdit)
        pwEdit = findViewById(R.id.pwEdit)
        btnEye = findViewById(R.id.btnEye)

        profileBtn = findViewById(R.id.profileBtn)
        profileName = findViewById(R.id.profileName)
        saveProfileBtn = findViewById(R.id.saveProfileBtn)
        deleteProfileBtn = findViewById(R.id.deleteProfileBtn)
        profileHint = findViewById(R.id.profileHint)
        profileHintIcon = findViewById(R.id.profileHintIcon)

        connTarget = findViewById(R.id.connTarget)
        warnBox = findViewById(R.id.warnBox)
        warnText = findViewById(R.id.warnText)
        lockNote = findViewById(R.id.lockNote)

        qualityChip = findViewById(R.id.qualityChip)
        qCodec = findViewById(R.id.qCodec)
        qRate = findViewById(R.id.qRate)
        qKbps = findViewById(R.id.qKbps)
        qBytes = findViewById(R.id.qBytes)
        qDesc = findViewById(R.id.qDesc)

        presetButtons = mapOf(
            "economico" to findViewById<LinearLayout>(R.id.presetEconomico),
            "equilibrado" to findViewById<LinearLayout>(R.id.presetEquilibrado),
            "maxima" to findViewById<LinearLayout>(R.id.presetMaxima),
        )
        presetNames = mapOf(
            "economico" to findViewById<TextView>(R.id.presetEconomicoName),
            "equilibrado" to findViewById<TextView>(R.id.presetEquilibradoName),
            "maxima" to findViewById<TextView>(R.id.presetMaximaName),
        )
        presetKbps = mapOf(
            "economico" to findViewById<TextView>(R.id.presetEconomicoKbps),
            "equilibrado" to findViewById<TextView>(R.id.presetEquilibradoKbps),
            "maxima" to findViewById<TextView>(R.id.presetMaximaKbps),
        )

        statsCard = findViewById(R.id.statsCard)
        stSends = findViewById(R.id.stSends)
        stRtt = findViewById(R.id.stRtt)
        stLoss = findViewById(R.id.stLoss)

        batteryCard = findViewById(R.id.batteryCard)
        btnBatteryAllow = findViewById(R.id.btnBatteryAllow)
        btnBatteryLater = findViewById(R.id.btnBatteryLater)

        liveChip = findViewById(R.id.liveChip)
        liveDot = findViewById(R.id.liveDot)
        liveLabel = findViewById(R.id.liveLabel)
        barDot = findViewById(R.id.barDot)
        barState = findViewById(R.id.barState)
        barDetail = findViewById(R.id.barDetail)
        toggleBtn = findViewById(R.id.toggleBtn)
        toggleIcon = findViewById(R.id.toggleIcon)
        toggleLabel = findViewById(R.id.toggleLabel)
    }

    private fun wireViews() {
        val watcher = object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
            override fun afterTextChanged(s: Editable?) {
                updateUi()
            }
        }
        ipEdit.addTextChangedListener(watcher)
        portEdit.addTextChangedListener(watcher)
        pwEdit.addTextChangedListener(watcher)

        profileBtn.setOnClickListener { chooseProfile() }
        saveProfileBtn.setOnClickListener { onSaveProfile() }
        deleteProfileBtn.setOnClickListener { onDeleteProfile() }
        btnEye.setOnClickListener { togglePassword() }

        presetButtons.forEach { (key, view) ->
            view.setOnClickListener { selectQuality(key) }
        }

        btnBatteryAllow.setOnClickListener { requestBatteryExemption() }
        btnBatteryLater.setOnClickListener {
            batteryDismissed = true
            updateUi()
        }

        toggleBtn.setOnClickListener {
            if (StreamState.isStreaming()) stopStreaming() else requestStart()
        }
    }

    private fun restoreLastProfile() {
        val name = prefs.getString(KEY_LAST_PROFILE, null) ?: return
        val profile = profileStore.get(name)
        if (profile == null) {
            prefs.edit().remove(KEY_LAST_PROFILE).apply()
            return
        }
        applyProfile(profile)
    }

    private fun showConfig(config: StreamConfig) {
        ipEdit.setText(config.ip)
        portEdit.setText(config.port.toString())
        pwEdit.setText(config.password)
        qualityKey = Protocol.normalizePreset(config.presetKey)
        applyQuality()
    }

    private fun applyProfile(profile: Profile) {
        ipEdit.setText(profile.ip)
        portEdit.setText(profile.port.toString())
        pwEdit.setText(profile.password)
        selectedProfile = profile.name
        qualityKey = Protocol.normalizePreset(profile.preset)
        applyQuality()
        updateUi()
    }

    private fun chooseProfile() {
        if (StreamState.isStreaming()) return
        val profiles = profileStore.list()
        if (profiles.isEmpty()) {
            toast("No hay perfiles guardados")
            return
        }
        val names = profiles.map { it.name }.toTypedArray()
        AlertDialog.Builder(this)
            .setTitle(R.string.choose_profile)
            .setItems(names) { _, which ->
                val profile = profiles[which]
                applyProfile(profile)
                rememberProfile(profile.name)
            }
            .setNegativeButton("Cerrar", null)
            .show()
    }

    private fun onSaveProfile() {
        val error = validate()
        if (error != null) {
            toast(error)
            return
        }
        showNameDialog(selectedProfile ?: "") { name ->
            val profile = Profile(
                name = name,
                ip = ipEdit.text.toString().trim(),
                port = portEdit.text.toString().trim().toInt(),
                password = pwEdit.text.toString(),
                preset = qualityKey,
            )
            profileStore.save(profile)
            selectedProfile = name
            rememberProfile(name)
            updateUi()
            toast("Perfil '$name' guardado")
        }
    }

    private fun showNameDialog(prefill: String, onOk: (String) -> Unit) {
        val input = EditText(this).apply {
            hint = "Nombre del perfil"
            setSingleLine(true)
            setText(prefill)
            setSelection(text.length)
            setTextColor(getColor(R.color.ink))
            setHintTextColor(getColor(R.color.ink3))
        }
        val container = FrameLayout(this).apply {
            setPadding(dp(24), dp(8), dp(24), 0)
            addView(
                input,
                FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                ),
            )
        }
        AlertDialog.Builder(this)
            .setTitle(R.string.save_profile)
            .setView(container)
            .setPositiveButton("Guardar") { _, _ ->
                val name = input.text.toString().trim()
                if (name.isEmpty()) toast("Ingresa un nombre") else onOk(name)
            }
            .setNegativeButton("Cancelar", null)
            .show()
    }

    private fun onDeleteProfile() {
        val name = selectedProfile
        if (name == null) {
            toast("Elige un perfil para eliminar")
            return
        }
        AlertDialog.Builder(this)
            .setTitle(R.string.delete_profile)
            .setMessage("¿Eliminar el perfil '$name'?")
            .setPositiveButton("Eliminar") { _, _ ->
                profileStore.delete(name)
                selectedProfile = null
                prefs.edit().remove(KEY_LAST_PROFILE).apply()
                updateUi()
            }
            .setNegativeButton("Cancelar", null)
            .show()
    }

    private fun rememberProfile(name: String) {
        prefs.edit().putString(KEY_LAST_PROFILE, name).apply()
    }

    private fun selectQuality(key: String) {
        if (StreamState.isStreaming()) return
        qualityKey = Protocol.normalizePreset(key)
        applyQuality()
        updateUi()
    }

    private fun applyQuality() {
        val quality = Protocol.quality(qualityKey)
        qualityChip.text = "${quality.codec} · ${quality.rateLabel} · ${quality.kbps} kbps"
        qCodec.text = quality.codec
        qRate.text = quality.rateLabel
        qKbps.text = "${quality.kbps} kbps"
        qBytes.text = quality.bytes
        qDesc.text = quality.description

        presetButtons.forEach { (key, view) ->
            val active = key == quality.key
            if (active) {
                view.setBackgroundResource(R.drawable.bg_seg_active)
            } else {
                view.setBackgroundColor(android.graphics.Color.TRANSPARENT)
            }
            presetNames[key]?.setTextColor(
                getColor(if (active) R.color.ink else R.color.ink3),
            )
            presetKbps[key]?.setTextColor(
                getColor(if (active) R.color.ink2 else R.color.ink3),
            )
        }
    }

    private fun togglePassword() {
        pwShown = !pwShown
        val position = pwEdit.selectionEnd
        pwEdit.inputType = if (pwShown) {
            InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
        } else {
            InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
        }
        pwEdit.typeface = Typeface.MONOSPACE
        pwEdit.setSelection(position)
        btnEye.setImageResource(if (pwShown) R.drawable.ic_eye_on else R.drawable.ic_eye)
        btnEye.contentDescription =
            if (pwShown) "Ocultar contraseña" else "Mostrar contraseña"
    }

    private fun requestStart() {
        val error = validate()
        if (error != null) {
            toast(error)
            updateUi()
            return
        }
        val missing = requiredPermissions().filter {
            checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED
        }
        if (missing.isNotEmpty()) {
            requestPermissions(missing.toTypedArray(), REQ_PERMISSIONS)
            return
        }
        startStreaming()
    }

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
        if (requestCode != REQ_PERMISSIONS) return
        val granted = grantResults.isNotEmpty() &&
            grantResults.all { it == PackageManager.PERMISSION_GRANTED }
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
        val config = StreamConfig(ip, port, password, qualityKey)
        StreamState.requestStart(config)
        try {
            startForegroundService(MicStreamService.startIntent(this, config))
        } catch (e: Exception) {
            StreamState.markIdle()
            toast("No se pudo iniciar: ${e.message}")
            return
        }
        updateUi()
    }

    private fun stopStreaming() {
        if (StreamState.isStreaming()) {
            StreamState.requestStop()
            startService(MicStreamService.stopIntent(this))
        }
        updateUi()
    }

    private fun validate(): String? {
        val port = portEdit.text.toString().trim().toIntOrNull() ?: -1
        return StreamConfig.validate(ipEdit.text.toString(), port, pwEdit.text.toString())
    }

    private fun updateUi() {
        val live = StreamState.isStreaming()
        val error = validate()
        val valid = error == null
        val config = StreamState.config

        val target = when {
            live && config != null -> "${config.ip}:${config.port}"
            ipEdit.text.toString().trim().isNotEmpty() ->
                "${ipEdit.text.toString().trim()}:${portEdit.text.toString().trim()}"
            else -> getString(R.string.target_none)
        }
        connTarget.text = target

        warnBox.visibility = if (!valid && !live) View.VISIBLE else View.GONE
        warnText.text = error ?: ""
        lockNote.visibility = if (live) View.VISIBLE else View.GONE

        profileName.text = selectedProfile ?: getString(R.string.profile_none)
        val hasProfile = selectedProfile != null
        profileHint.text = getString(
            if (hasProfile) R.string.profile_hint_saved else R.string.profile_hint_empty,
        )
        profileHintIcon.visibility = if (hasProfile) View.VISIBLE else View.GONE

        when {
            live -> {
                liveChip.setBackgroundResource(R.drawable.bg_status_chip_live)
                liveDot.setBackgroundResource(R.drawable.bg_dot_live)
                liveLabel.text = "En vivo"
                liveLabel.setTextColor(getColor(R.color.leaf_dark))
                barDot.setBackgroundResource(R.drawable.bg_dot_live)
                barState.text = getString(R.string.bar_live)
                barState.setTextColor(getColor(R.color.leaf_dark))
            }
            !valid -> {
                liveChip.setBackgroundResource(R.drawable.bg_status_chip_invalid)
                liveDot.setBackgroundResource(R.drawable.bg_dot_invalid)
                liveLabel.text = "Revisa"
                liveLabel.setTextColor(getColor(R.color.blue))
                barDot.setBackgroundResource(R.drawable.bg_dot_invalid)
                barState.text = getString(R.string.bar_invalid)
                barState.setTextColor(getColor(R.color.blue))
            }
            else -> {
                liveChip.setBackgroundResource(R.drawable.bg_status_chip_idle)
                liveDot.setBackgroundResource(R.drawable.bg_dot_idle)
                liveLabel.text = "Listo"
                liveLabel.setTextColor(getColor(R.color.ink3))
                barDot.setBackgroundResource(R.drawable.bg_dot_idle)
                barState.text = getString(R.string.bar_ready)
                barState.setTextColor(getColor(R.color.ink2))
            }
        }
        if (!live) {
            barDetail.text = if (valid) target else ""
        }

        if (live) {
            toggleLabel.text = getString(R.string.detener)
            toggleLabel.setTextColor(getColor(R.color.ink2))
            toggleIcon.setImageResource(R.drawable.ic_power_ink)
            toggleBtn.setBackgroundResource(R.drawable.bg_btn_stop)
            toggleBtn.isEnabled = true
            toggleBtn.alpha = 1f
        } else {
            toggleLabel.text = getString(R.string.transmitir)
            toggleLabel.setTextColor(getColor(R.color.cream))
            toggleIcon.setImageResource(R.drawable.ic_power_cream)
            toggleBtn.setBackgroundResource(R.drawable.bg_btn_primary)
            toggleBtn.isEnabled = valid
            toggleBtn.alpha = if (valid) 1f else 0.45f
        }

        val editable = !live
        profileBtn.isEnabled = editable
        profileBtn.alpha = if (editable) 1f else 0.55f
        saveProfileBtn.isEnabled = editable
        saveProfileBtn.alpha = if (editable) 1f else 0.55f
        deleteProfileBtn.isEnabled = editable && hasProfile
        deleteProfileBtn.alpha = if (editable && hasProfile) 1f else 0.4f

        val fieldAlpha = if (editable) 1f else 0.55f
        ipEdit.isEnabled = editable
        ipEdit.alpha = fieldAlpha
        portEdit.isEnabled = editable
        portEdit.alpha = fieldAlpha
        pwEdit.isEnabled = editable
        pwEdit.alpha = fieldAlpha
        btnEye.isEnabled = editable
        btnEye.alpha = if (editable) 1f else 0.4f

        presetButtons.forEach { (_, view) ->
            view.isEnabled = editable
            view.alpha = if (editable) 1f else 0.55f
        }

        statsCard.visibility = if (live) View.VISIBLE else View.GONE
        batteryCard.visibility =
            if (!live && !batteryDismissed && !batteryExempt) View.VISIBLE else View.GONE

        if (live) {
            updateStats()
            startStatsLoop()
        } else {
            stopStatsLoop()
            stSends.text = "0"
            stRtt.text = "—"
            stLoss.text = "—"
        }
    }

    private fun startStatsLoop() {
        if (statsRunning) return
        statsRunning = true
        statsHandler.post(statsRunnable)
    }

    private fun stopStatsLoop() {
        statsHandler.removeCallbacks(statsRunnable)
        statsRunning = false
    }

    private fun updateStats() {
        val stats = StreamState.senderStats
        if (stats == null) {
            stSends.text = "0"
            stRtt.text = "—"
            stLoss.text = "—"
            barDetail.text = "RTT — · Pérdida —"
            return
        }
        val m = stats.snapshot()
        val sends = m["sends"] as Int
        val feedbacks = m["fb_recv"] as Int
        val rttMs = m["fb_rtt_avg_ms"] as Double
        val lossBp = m["loss_bp"] as Int

        stSends.text = NumberFormat.getIntegerInstance(Locale.getDefault()).format(sends)
        val rttText = if (rttMs > 0.0) "${rttMs.roundToInt()} ms" else "—"
        val lossText = if (feedbacks > 0) {
            String.format(Locale.getDefault(), "%.1f %%", lossBp / 100.0)
        } else {
            "—"
        }
        stRtt.text = rttText
        stLoss.text = lossText
        barDetail.text = "RTT $rttText · Pérdida $lossText"
    }

    private fun refreshBatteryExempt() {
        batteryExempt =
            (getSystemService(POWER_SERVICE) as PowerManager)
                .isIgnoringBatteryOptimizations(packageName)
    }

    private fun requestBatteryExemption() {
        try {
            startActivity(
                Intent(
                    Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS,
                    Uri.parse("package:$packageName"),
                )
            )
        } catch (_: Exception) {
            toast("Abre los ajustes de batería y permite MicStream")
        }
    }

    private fun toast(message: String) {
        Toast.makeText(this, message, Toast.LENGTH_LONG).show()
    }

    private fun dp(value: Int): Int =
        (value * resources.displayMetrics.density).roundToInt()

    companion object {
        private const val REQ_PERMISSIONS = 2001
        private const val PREFS_NAME = "micstream"
        private const val KEY_LAST_PROFILE = "last_profile"
    }
}
