package com.example.micstream

import java.util.concurrent.atomic.AtomicLong

/**
 * Estadísticas de diagnóstico del emisor para detectar dónde se acumula la
 * latencia:
 *
 * - Tiempo que tarda el envío UDP de cada paquete de audio (`send_*`): si sube
 *   a cientos de ms, hay bloqueo/congestión en el socket de envío.
 * - RTT del ciclo audio -> feedback (`fb_rtt_*`): tiempo entre que se manda un
 *   paquete de audio (seq) y llega su feedback con ese mismo seq. Incluye el
 *   intervalo de feedback del receptor (~1 s), por lo que un valor creciente
 *   indica acumulación en la ruta de envío o de recepción.
 * - Intervalo entre feedbacks recibidos (`fb_interval_ms`): debe rondar 1000 ms;
 *   si crece, el receptor o la red están retrasando el feedback.
 *
 * Hilo seguro: el hilo de captura llama a `recordSend`, el hilo de feedback a
 * `recordFeedback`. Los contadores usan `AtomicLong`/`volatile`.
 */
class SenderStats {

    @Volatile
    var sendCount: Int = 0
        private set

    private val sendUsTotal = AtomicLong(0)

    @Volatile
    var sendUsMax: Long = 0
        private set

    @Volatile
    var fbCount: Int = 0
        private set

    private val fbRttUsTotal = AtomicLong(0)
    private val fbRttCount = AtomicLong(0)

    @Volatile
    var fbRttUsMax: Long = 0
        private set

    @Volatile
    var lastLossBp: Int = 0
        private set

    @Volatile
    var lastFbIntervalMs: Long = 0
        private set

    @Volatile
    var duplicating: Boolean = false

    private val lastFbRecvUs = AtomicLong(0)

    /** Registra la duración de un envío UDP de audio (microsegundos). */
    fun recordSend(durationUs: Long) {
        sendCount++
        sendUsTotal.addAndGet(durationUs)
        if (durationUs > sendUsMax) sendUsMax = durationUs
    }

    /** Registra la llegada de un feedback con su RTT calculado (microsegundos). */
    fun recordFeedback(rttUs: Long, lossBp: Int, recvUs: Long) {
        fbCount++
        if (rttUs > 0) {
            fbRttUsTotal.addAndGet(rttUs)
            fbRttCount.incrementAndGet()
            if (rttUs > fbRttUsMax) fbRttUsMax = rttUs
        }
        lastLossBp = lossBp
        val prev = lastFbRecvUs.getAndSet(recvUs)
        if (prev > 0) lastFbIntervalMs = (recvUs - prev) / 1000
    }

    fun avgSendUs(): Long = if (sendCount > 0) sendUsTotal.get() / sendCount else 0

    fun avgFbRttUs(): Long = if (fbRttCount.get() > 0) fbRttUsTotal.get() / fbRttCount.get() else 0

    fun snapshot(): Map<String, Any> = mapOf(
        "sends" to sendCount,
        "send_avg_ms" to avgSendUs() / 1000.0,
        "send_max_ms" to sendUsMax / 1000.0,
        "fb_recv" to fbCount,
        "fb_rtt_avg_ms" to avgFbRttUs() / 1000.0,
        "fb_rtt_max_ms" to fbRttUsMax / 1000.0,
        "fb_interval_ms" to lastFbIntervalMs,
        "loss_bp" to lastLossBp,
        "duplicating" to duplicating,
    )
}
