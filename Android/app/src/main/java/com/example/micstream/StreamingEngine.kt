package com.example.micstream

import android.content.Context
import android.net.wifi.WifiManager
import android.os.PowerManager
import java.util.concurrent.atomic.AtomicLong

/**
 * Motor de transmisión: captura el micrófono, cifra y envía por UDP.
 * Se ejecuta dentro de MicStreamService para seguir funcionando con la
 * pantalla apagada y en segundo plano. `start`/`stop` son sobreescribibles
 * para facilitar las pruebas (Robolectric).
 *
 * Usa el protocolo v2 (nonce derivado de session+seq). En los niveles Opus
 * codifica con MediaCodec y, si el dispositivo no tiene encoder, cae a PCM.
 */
open class StreamingEngine(
    private val context: Context,
    val config: StreamConfig,
) {
    private var capturer: AudioCapturer? = null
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
        val preset = config.preset

        val s = UdpSender()
        s.configure(config.ip, config.port)
        s.open()
        sender = s
        StreamState.senderStats = s.stats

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
                startCapturer(preset) { bytes, captureMs ->
                    lastCaptureMs = captureMs
                    enc.push(bytes)
                }
            } else {
                enc.close()
            }
        }
        if (!opusOk) {
            startCapturer(preset) { bytes, captureMs ->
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

    private fun startCapturer(preset: Protocol.Preset,
                              onChunk: (ByteArray, Long) -> Unit) {
        val cap = AudioCapturer(preset.rate, preset.chunkBytes, onChunk)
        cap.start()
        capturer = cap
    }

    open fun stop() {
        capturer?.stop()
        capturer = null
        opusEncoder?.close()
        opusEncoder = null
        sender?.close()
        sender = null
        StreamState.senderStats = null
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
