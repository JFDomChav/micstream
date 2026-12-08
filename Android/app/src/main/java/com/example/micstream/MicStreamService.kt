package com.example.micstream

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper

/**
 * Servicio en primer plano que mantiene la transmisión activa con la pantalla
 * apagada y al cambiar de app. Muestra una notificación persistente
 * ("La aplicación está transmitiendo audio") que no se puede quitar.
 *
 * Iniciar/detener se serializan con un Handler (mismo hilo principal) y se
 * reconcilian con la máquina de estados [StreamState], de modo que los toggles
 * rápidos Iniciar/Detener no dejen el sistema en un estado inconsistente.
 * `stopSelfResult` evita destruir el servicio si llegó un nuevo "iniciar".
 */
open class MicStreamService : Service() {

    private val cmdHandler = Handler(Looper.getMainLooper())
    private var engine: StreamingEngine? = null
    private lateinit var prefs: SharedPreferences

    override fun onCreate() {
        super.onCreate()
        prefs = getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        createNotificationChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> cmdHandler.post { doStop(startId) }
            ACTION_PAUSE -> cmdHandler.post { engine?.setPaused(true) }
            ACTION_RESUME -> cmdHandler.post { engine?.setPaused(false) }
            else -> cmdHandler.post { doStart(intent, startId) }
        }
        return START_STICKY
    }

    /** Sobreescribible en tests para inyectar un motor simulado. */
    protected open fun createEngine(config: StreamConfig): StreamingEngine {
        return StreamingEngine(this, config)
    }

    private fun doStart(intent: Intent?, startId: Int) {
        // Un startForegroundService SIEMPRE exige pasar a foreground dentro del
        // plazo, incluso si el servicio ya estaba en foreground. Si el retorno
        // temprano (idempotente) no lo hiciera, el sistema mataría el servicio
        // y la transmisión se cortaría.
        startForeground(NOTIF_ID, buildNotification())
        val cfg = configFromIntent(intent) ?: StreamState.config ?: configFromPrefs()
        if (cfg == null) {
            doStop(startId)
            return
        }
        // Ya transmitiendo con la misma config -> idempotente.
        if (StreamState.state == StreamState.State.STREAMING &&
            engine != null && engine?.config == cfg
        ) {
            return
        }
        StreamState.requestStart(cfg)
        saveConfigToPrefs(cfg)

        engine?.stop()
        engine = createEngine(cfg)
        try {
            engine?.start()
            StreamState.markStarted()
        } catch (e: Exception) {
            engine?.stop()
            engine = null
            StreamState.markIdle()
            stopForeground(true)
            stopSelfResult(startId)
        }
    }

    private fun doStop(startId: Int) {
        StreamState.requestStop()
        engine?.stop()
        engine = null
        StreamState.markIdle()
        stopForeground(true)
        stopSelfResult(startId)
    }

    override fun onDestroy() {
        // El servicio se destruye de verdad: apagar el motor sí o sí.
        engine?.stop()
        engine = null
        StreamState.markIdle()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun buildNotification(): Notification {
        val contentIntent = PendingIntent.getActivity(
            this, 0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val builder = Notification.Builder(this, CHANNEL_ID)
            .setContentTitle("MicStream")
            .setContentText("La aplicación está transmitiendo audio")
            .setSmallIcon(R.drawable.ic_stat_mic)
            .setOngoing(true)
            .setCategory(Notification.CATEGORY_SERVICE)
            .setContentIntent(contentIntent)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            builder.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
        }
        return builder.build()
    }

    private fun createNotificationChannel() {
        val channel = NotificationChannel(
            CHANNEL_ID,
            "Transmisión de audio",
            NotificationManager.IMPORTANCE_LOW,
        ).apply {
            description = "Notificación persistente mientras se transmite audio"
            setShowBadge(false)
        }
        getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
    }

    private fun configFromIntent(intent: Intent?): StreamConfig? {
        if (intent == null) return null
        val ip = intent.getStringExtra(EXTRA_IP) ?: return null
        val port = intent.getIntExtra(EXTRA_PORT, -1)
        val password = intent.getStringExtra(EXTRA_PASSWORD) ?: return null
        val presetKey = intent.getStringExtra(EXTRA_PRESET) ?: "voz"
        val sourcePath = intent.getStringExtra(EXTRA_SOURCE)
        return StreamConfig(ip, port, password, presetKey, sourcePath)
    }

    private fun saveConfigToPrefs(config: StreamConfig) {
        prefs.edit()
            .putString(EXTRA_IP, config.ip)
            .putInt(EXTRA_PORT, config.port)
            .putString(EXTRA_PASSWORD, config.password)
            .putString(EXTRA_PRESET, config.presetKey)
            .apply()
    }

    private fun configFromPrefs(): StreamConfig? {
        val ip = prefs.getString(EXTRA_IP, null) ?: return null
        val port = prefs.getInt(EXTRA_PORT, -1)
        val password = prefs.getString(EXTRA_PASSWORD, null) ?: return null
        val presetKey = prefs.getString(EXTRA_PRESET, "voz") ?: "voz"
        return StreamConfig(ip, port, password, presetKey)
    }

    companion object {
        const val ACTION_START = "com.example.micstream.action.START"
        const val ACTION_STOP = "com.example.micstream.action.STOP"
        const val ACTION_PAUSE = "com.example.micstream.action.PAUSE"
        const val ACTION_RESUME = "com.example.micstream.action.RESUME"
        const val NOTIF_ID = 1001
        const val CHANNEL_ID = "transmision"

        const val EXTRA_IP = "ip"
        const val EXTRA_PORT = "port"
        const val EXTRA_PASSWORD = "password"
        const val EXTRA_PRESET = "preset"
        const val EXTRA_SOURCE = "source"
        private const val PREFS_NAME = "micstream"

        fun startIntent(context: Context, config: StreamConfig): Intent =
            Intent(context, MicStreamService::class.java)
                .setAction(ACTION_START)
                .putExtra(EXTRA_IP, config.ip)
                .putExtra(EXTRA_PORT, config.port)
                .putExtra(EXTRA_PASSWORD, config.password)
                .putExtra(EXTRA_PRESET, config.presetKey)
                .putExtra(EXTRA_SOURCE, config.sourcePath)

        fun stopIntent(context: Context): Intent =
            Intent(context, MicStreamService::class.java).setAction(ACTION_STOP)

        fun pauseIntent(context: Context): Intent =
            Intent(context, MicStreamService::class.java).setAction(ACTION_PAUSE)

        fun resumeIntent(context: Context): Intent =
            Intent(context, MicStreamService::class.java).setAction(ACTION_RESUME)
    }
}
