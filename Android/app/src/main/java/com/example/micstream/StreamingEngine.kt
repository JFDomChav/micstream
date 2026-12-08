package com.example.micstream

import android.content.Context
import android.net.wifi.WifiManager
import android.os.PowerManager
import java.util.concurrent.atomic.AtomicLong

/**
 * Motor de transmisión: captura el micrófono **o** decodifica una canción,
 * cifra y envía por UDP.
 * Se ejecuta dentro de MicStreamService para seguir funcionando con la
 * pantalla apagada y en segundo plano. `start`/`stop` son sobreescribibles
 * para facilitar las pruebas (Robolectric).
 *
 * Usa el protocolo v2 (nonce derivado de session+seq). Para el preset "opus"
 * codifica con MediaCodec y, si el dispositivo no tiene encoder, cae a PCM.
 *
 * Con `config.sourcePath` la fuente es el archivo: PCM16 mono a la **tasa del
 * propio archivo** (sin remuestrear en el móvil, salvo que sea > 48 kHz o el
 * preset sea Opus). Así el receptor recibe exactamente lo que decodificó el
 * códec y puede escucharlo sin procesar.
 */
open class StreamingEngine(
    private val context: Context,
    val config: StreamConfig,
) {
    private var capturer: AudioCapturer? = null
    private var fileSource: PcmFileSource? = null
    private var opusEncoder: OpusEncoder? = null
    private var sender: UdpSender? = null
    private var wakeLock: PowerManager.WakeLock? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private val seq = AtomicLong(0)
    private val session: Int = Crypto.newSession()

    /** Último instante de captura (epoch ms) reportado por la fuente. Se usa
     * como `sent_ms` para los frames Opus (el código del encoder no conoce el
     * timestamp del chunk). */
    @Volatile
    private var lastCaptureMs: Long = System.currentTimeMillis()

    open fun start() {
        val key = Crypto.deriveKey(config.password)
        val selected = config.preset
        val preset = effectivePreset(selected)

        val s = UdpSender()
        s.configure(config.ip, config.port)
        s.open()
        sender = s
        StreamState.senderStats = s.stats
        StreamState.paused = false
        StreamState.fileFinished = false

        var opusOk = false
        if (preset.format == Protocol.FORMAT_OPUS) {
            val enc = OpusEncoder(
                preset.rate,
                preset.channels,
                preset.bitRate,
                preset.frameMs,
            ) { bytes ->
                val seqN = seq.getAndIncrement()
                val pkt = PacketBuilder.buildV2(
                    key, session, seqN, preset.rate,
                    Protocol.FORMAT_OPUS, lastCaptureMs, s.fbPort, bytes,
                )
                sender?.send(pkt, seqN)
            }
            if (enc.start()) {
                opusEncoder = enc
                opusOk = true
                startSource(preset) { bytes, captureMs ->
                    lastCaptureMs = captureMs
                    enc.push(bytes)
                }
            } else {
                enc.close()
            }
        }
        if (!opusOk) {
            startSource(preset) { bytes, captureMs ->
                val seqN = seq.getAndIncrement()
                val pkt = PacketBuilder.buildV2(
                    key, session, seqN, preset.rate,
                    Protocol.FORMAT_PCM16, captureMs, sender?.fbPort ?: 0, bytes,
                )
                sender?.send(pkt, seqN)
            }
        }
        acquireLocks()
    }

    /**
     * Con archivo: PCM a la tasa del archivo (el preset solo aporta el tamaño de
     * chunk). Opus siempre a 48 kHz. Un archivo a 96 kHz se baja a 48 kHz.
     */
    private fun effectivePreset(preset: Protocol.Preset): Protocol.Preset {
        val path = config.sourcePath ?: return preset
        if (preset.format == Protocol.FORMAT_OPUS) return preset
        val fileRate = PcmFileSource.probeRate(path)
        val rate = when {
            fileRate in 8_000..48_000 -> fileRate
            fileRate > 48_000 -> 48_000
            else -> preset.rate
        }
        return preset.copy(rate = rate)
    }

    private fun startSource(preset: Protocol.Preset,
                            onChunk: (ByteArray, Long) -> Unit) {
        val path = config.sourcePath
        if (path != null) {
            val src = PcmFileSource(
                path, preset.rate, preset.chunkBytes, onChunk,
            ) { StreamState.fileFinished = true }
            src.start()
            fileSource = src
        } else {
            val cap = AudioCapturer(preset.rate, preset.chunkBytes, onChunk)
            cap.start()
            capturer = cap
        }
    }

    /** Pausa/reanuda la fuente (solo tiene efecto con archivo). */
    open fun setPaused(value: Boolean) {
        StreamState.paused = value
        fileSource?.setPaused(value)
    }

    open fun stop() {
        capturer?.stop()
        capturer = null
        fileSource?.stop()
        fileSource = null
        opusEncoder?.close()
        opusEncoder = null
        sender?.close()
        sender = null
        StreamState.senderStats = null
        StreamState.paused = false
        releaseLocks()
    }

    private fun acquireLocks() {
        // Usar applicationContext: el motor puede sobrevivir a la destrucción
        // del Service (restart race) y los locks no dependen de la Activity.
        val ctx = context.applicationContext
        val pm = ctx.getSystemService(Context.POWER_SERVICE) as PowerManager
        wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "MicStream:Audio").apply {
            setReferenceCounted(false)
            acquire()
        }
        val wm = ctx.getSystemService(Context.WIFI_SERVICE) as WifiManager
        wifiLock = wm.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "MicStream:Audio").apply {
            setReferenceCounted(false)
            acquire()
        }
    }

    private fun releaseLocks() {
        try {
            wakeLock?.release()
        } catch (_: Exception) {
        }
        try {
            wifiLock?.release()
        } catch (_: Exception) {
        }
        wakeLock = null
        wifiLock = null
    }
}
