package com.example.micstream

import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.Build
import android.os.Process
import android.os.SystemClock

/**
 * Captura PCM16 mono del micrófono en un hilo dedicado y entrega chunks del
 * tamaño configurado (ver Protocol.Preset).
 *
 * Baja latencia y robustez en segundo plano:
 * - Fuente `UNPROCESSED` (API 24+) si está disponible: evita el DSP del sistema
 *   (AEC/NS/AGC), que añade decenas de ms. Si el dispositivo no la soporta, se
 *   usa `MIC`.
 * - El hilo corre con prioridad de audio urgente y las lecturas parciales de
 *   `AudioRecord.read` se ACUMULAN en vez de descartarse (evita que un `read`
 *   que devuelve menos bytes de los pedidos tire audio y reduzca el ritmo de
 *   envío a una fracción del real).
 * - **Sin descartes**: si el sistema retrasa el despacho del hilo (throttling
 *   en segundo plano, pantalla apagada), NO se tira audio: se lee el backlog y
 *   se envía lo antes posible (ráfaga) para que el receptor no se quede sin
 *   datos. Solo se reancla la cadencia cuando el atraso supera el propio buffer
 *   de AudioRecord (el hardware ya perdió audio). Así el ritmo medio real no
 *   baja y desaparece el déficit que provocaba underruns/cortes.
 * - `onChunk(bytes, captureMs)` entrega el **instante real de captura** (epoch
 *   ms, según la cadencia programada): aunque el hilo se retrase, el receptor
 *   puede distinguir el audio viejo del fresco y descartarlo, en vez de
 *   reproducirlo con segundos de retraso.
 * - Buffer de captura `chunkBytes * 16` (fallback seguro) para absorber el
 *   jitter del hilo sin perder audio en retrasos cortos.
 */
class AudioCapturer(
    private val sampleRate: Int,
    private val chunkBytes: Int,
    private val onChunk: (ByteArray, Long) -> Unit,
) {
    private var record: AudioRecord? = null
    private var thread: Thread? = null
    @Volatile private var running = false

    private val chunkMs: Long get() = chunkBytes / 2 * 1000L / sampleRate

    fun start() {
        val minBuf = AudioRecord.getMinBufferSize(
            sampleRate,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT,
        )
        if (minBuf <= 0) {
            throw IllegalStateException("AudioRecord.getMinBufferSize falló (minBuf=$minBuf)")
        }
        val source = pickSource()
        val rec = createRecord(source, bufferSize(sampleRate, chunkBytes, minBuf))
            ?: createRecord(source, maxOf(minBuf, chunkBytes * 4))
            ?: createRecord(MediaRecorder.AudioSource.MIC, maxOf(minBuf, chunkBytes * 4))
            ?: throw IllegalStateException("AudioRecord no inicializado")
        rec.startRecording()
        record = rec
        running = true
        thread = Thread({ readLoop(rec) }, "AudioCapturer").also {
            it.priority = Thread.MAX_PRIORITY
            it.start()
        }
    }

    fun stop() {
        running = false
        thread?.interrupt()
        thread?.join(500)
        thread = null
        record?.stop()
        record?.release()
        record = null
    }

    private fun readLoop(rec: AudioRecord) {
        Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
        val tmp = ByteArray(chunkBytes * 2)
        val pending = ByteArray(chunkBytes)
        var pendingLen = 0
        // Cadencia programada (elapsedRealtime): el instante en que el chunk en
        // curso DEBERÍA haber sido capturado. Sirve para calcular el `sent_ms`
        // real de captura aunque el hilo se retrase.
        var nextEmitMs = 0L
        // Ancla elapsedRealtime -> epoch, para reportar el instante de captura
        // en el mismo dominio de reloj que el receptor.
        val epochOffsetMs = System.currentTimeMillis() - SystemClock.elapsedRealtime()
        // Si el hilo se atrasa más que el buffer de AudioRecord, el hardware ya
        // descartó audio: reanclamos la cadencia. Mientras tanto NO se descarta
        // nada: se lee y se envía el backlog lo antes posible (ráfaga) para que
        // el receptor no se quede sin datos.
        val maxLagMs = chunkMs * 16 + 50
        while (running) {
            val now = SystemClock.elapsedRealtime()
            if (nextEmitMs > 0 && now - nextEmitMs > maxLagMs) {
                nextEmitMs = now
                pendingLen = 0
            }
            val read = rec.read(tmp, 0, tmp.size, AudioRecord.READ_BLOCKING)
            if (read <= 0) continue
            var off = 0
            while (off < read) {
                val need = chunkBytes - pendingLen
                val take = minOf(need, read - off)
                System.arraycopy(tmp, off, pending, pendingLen, take)
                off += take
                pendingLen += take
                if (pendingLen == chunkBytes) {
                    if (nextEmitMs == 0L) nextEmitMs = now
                    val captureMs = epochOffsetMs + nextEmitMs
                    onChunk(pending.copyOf(), captureMs)
                    pendingLen = 0
                    nextEmitMs += chunkMs
                }
            }
        }
    }

    private fun createRecord(source: Int, bufferSize: Int): AudioRecord? {
        return try {
            val rec = AudioRecord(
                source,
                sampleRate,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
                bufferSize,
            )
            if (rec.state != AudioRecord.STATE_INITIALIZED) {
                rec.release()
                null
            } else {
                rec
            }
        } catch (e: Exception) {
            null
        }
    }

    companion object {
        /** Fuente de captura preferida (UNPROCESSED en API 24+, si no MIC). */
        fun pickSource(): Int =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                MediaRecorder.AudioSource.UNPROCESSED
            } else {
                MediaRecorder.AudioSource.MIC
            }

        /** Tamaño de buffer preferido: 16 chunks, nunca por debajo del mínimo del sistema. */
        fun bufferSize(sampleRate: Int, chunkBytes: Int, minBuf: Int): Int =
            maxOf(chunkBytes * 16, minBuf)
    }
}
