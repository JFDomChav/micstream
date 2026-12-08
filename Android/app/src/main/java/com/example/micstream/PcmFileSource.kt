package com.example.micstream

import android.media.AudioFormat
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import android.os.Process
import android.os.SystemClock
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.floor
import kotlin.math.roundToInt

/**
 * Fuente PCM desde un archivo de audio (MP3, FLAC, M4A, OGG/Opus, WAV...).
 *
 * Decodifica con `MediaExtractor` + `MediaCodec` a PCM16 **mono** y entrega
 * chunks del mismo tamaño y a la misma cadencia que [AudioCapturer], para
 * reutilizar sin cambios todo el camino de envío (cifrado, Opus, estadísticas).
 *
 * No procesa el audio: solo decodifica, mezcla a mono y —si la tasa del archivo
 * no es la del stream— remuestrea con interpolación lineal. Si coinciden (el
 * caso normal: el motor usa la tasa del archivo), los bytes son exactamente los
 * que decodificó el códec.
 *
 * Pausa: mientras está pausado no emite nada y reancla la cadencia, así al
 * reanudar no se envía una ráfaga con el audio acumulado.
 */
class PcmFileSource(
    private val path: String,
    private val targetRate: Int,
    private val chunkBytes: Int,
    private val onChunk: (ByteArray, Long) -> Unit,
    private val onFinished: () -> Unit,
) {
    private var thread: Thread? = null

    @Volatile
    private var running = false

    @Volatile
    private var paused = false

    fun start() {
        running = true
        thread = Thread({ runDecoder() }, "PcmFileSource").also { it.start() }
    }

    fun stop() {
        running = false
        thread?.interrupt()
        thread?.join(1_000)
        thread = null
    }

    fun setPaused(value: Boolean) {
        paused = value
    }

    private fun runDecoder() {
        Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
        val extractor = MediaExtractor()
        var codec: MediaCodec? = null
        var finishedNormally = false
        try {
            extractor.setDataSource(path)
            val track = pickAudioTrack(extractor)
            if (track < 0) throw IllegalStateException("el archivo no tiene pista de audio")
            extractor.selectTrack(track)
            val format = extractor.getTrackFormat(track)
            val mime = format.getString(MediaFormat.KEY_MIME)
                ?: throw IllegalStateException("pista sin MIME")
            var inRate = format.getInteger(MediaFormat.KEY_SAMPLE_RATE)
            var channels = format.getInteger(MediaFormat.KEY_CHANNEL_COUNT).coerceAtLeast(1)

            val decoder = MediaCodec.createDecoderByType(mime)
            codec = decoder
            decoder.configure(format, null, null, 0)
            decoder.start()

            var resampler: LinearResampler? =
                if (inRate != targetRate) LinearResampler(inRate, targetRate) else null

            val chunkSamples = chunkBytes / 2
            val pending = ShortArray(chunkSamples)
            var pendingLen = 0
            var inputDone = false
            var outputDone = false
            val info = MediaCodec.BufferInfo()

            var nextEmitMs = SystemClock.elapsedRealtime()
            val epochOffsetMs =
                System.currentTimeMillis() - SystemClock.elapsedRealtime()
            val chunkMs = chunkSamples * 1000L / targetRate
            var stalledSince = 0L

            while (running && !outputDone) {
                if (paused) {
                    SystemClock.sleep(20)
                    nextEmitMs = SystemClock.elapsedRealtime()
                    continue
                }
                if (!inputDone) {
                    val inIdx = decoder.dequeueInputBuffer(10_000)
                    if (inIdx >= 0) {
                        val buffer = decoder.getInputBuffer(inIdx)
                        val size = if (buffer != null) extractor.readSampleData(buffer, 0) else -1
                        if (size < 0) {
                            decoder.queueInputBuffer(
                                inIdx, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM,
                            )
                            inputDone = true
                        } else {
                            decoder.queueInputBuffer(
                                inIdx, 0, size, extractor.sampleTime, 0,
                            )
                            extractor.advance()
                        }
                    }
                }
                val outIdx = decoder.dequeueOutputBuffer(info, 10_000)
                if (outIdx == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                    // Algunos códecs (p. ej. HE-AAC) cambian la tasa al decodificar.
                    val outFormat = decoder.outputFormat
                    val newRate = outFormat.getInteger(MediaFormat.KEY_SAMPLE_RATE)
                    val newChannels = outFormat.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
                        .coerceAtLeast(1)
                    if (newRate != inRate || newChannels != channels) {
                        inRate = newRate
                        channels = newChannels
                        resampler = if (inRate != targetRate)
                            LinearResampler(inRate, targetRate) else null
                    }
                } else if (outIdx == MediaCodec.INFO_TRY_AGAIN_LATER) {
                    // Si ya no hay entrada y el códec no emite EOS, no girar
                    // para siempre: dar por terminado tras 2 s sin salida.
                    if (inputDone) {
                        val now = SystemClock.elapsedRealtime()
                        if (stalledSince == 0L) {
                            stalledSince = now
                        } else if (now - stalledSince > 2_000) {
                            outputDone = true
                            finishedNormally = true
                        }
                    }
                } else if (outIdx >= 0) {
                    stalledSince = 0L
                    val buffer = decoder.getOutputBuffer(outIdx)
                    if (buffer != null && info.size > 0) {
                        val pcm = readPcm(buffer, info, decoder.outputFormat)
                        val mono = downmix(pcm, channels)
                        val res = resampler?.process(mono) ?: mono
                        var off = 0
                        while (off < res.size) {
                            val take = minOf(chunkSamples - pendingLen, res.size - off)
                            System.arraycopy(res, off, pending, pendingLen, take)
                            pendingLen += take
                            off += take
                            if (pendingLen == chunkSamples) {
                                nextEmitMs = emit(pending, chunkSamples, nextEmitMs,
                                                  epochOffsetMs, chunkMs)
                                pendingLen = 0
                            }
                        }
                    }
                    decoder.releaseOutputBuffer(outIdx, false)
                    if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) {
                        outputDone = true
                        finishedNormally = true
                    }
                }
            }
            // Resto final: se completa con silencio (no se pierde la cola).
            if (running && pendingLen > 0) {
                java.util.Arrays.fill(pending, pendingLen, chunkSamples, 0)
                emit(pending, chunkSamples, nextEmitMs, epochOffsetMs, chunkMs)
            }
        } catch (_: InterruptedException) {
            // stop()
        } catch (_: Exception) {
            // Archivo corrupto o códec no soportado: se termina sin más.
        } finally {
            running = false
            try {
                codec?.stop()
            } catch (_: Exception) {
            }
            try {
                codec?.release()
            } catch (_: Exception) {
            }
            try {
                extractor.release()
            } catch (_: Exception) {
            }
            if (finishedNormally) onFinished()
        }
    }

    private fun emit(pending: ShortArray, count: Int, nextEmitMs: Long,
                     epochOffsetMs: Long, chunkMs: Long): Long {
        val now = SystemClock.elapsedRealtime()
        if (nextEmitMs > now) SystemClock.sleep(nextEmitMs - now)
        onChunk(shortsToBytes(pending, count), epochOffsetMs + nextEmitMs)
        return nextEmitMs + chunkMs
    }

    private fun pickAudioTrack(extractor: MediaExtractor): Int {
        for (i in 0 until extractor.trackCount) {
            val mime = extractor.getTrackFormat(i)
                .getString(MediaFormat.KEY_MIME) ?: continue
            if (mime.startsWith("audio/")) return i
        }
        return -1
    }

    private fun readPcm(buffer: ByteBuffer, info: MediaCodec.BufferInfo,
                        format: MediaFormat): ShortArray {
        buffer.position(info.offset)
        buffer.limit(info.offset + info.size)
        val encoding = if (format.containsKey(MediaFormat.KEY_PCM_ENCODING))
            format.getInteger(MediaFormat.KEY_PCM_ENCODING)
        else
            AudioFormat.ENCODING_PCM_16BIT
        return when (encoding) {
            AudioFormat.ENCODING_PCM_FLOAT -> {
                val fb = buffer.order(ByteOrder.LITTLE_ENDIAN).asFloatBuffer()
                ShortArray(fb.remaining()) {
                    (fb.get().coerceIn(-1f, 1f) * 32767f).roundToInt().toShort()
                }
            }
            AudioFormat.ENCODING_PCM_8BIT -> {
                ShortArray(buffer.remaining()) {
                    (((buffer.get().toInt() and 0xFF) - 128) shl 8).toShort()
                }
            }
            else -> {
                val sb = buffer.order(ByteOrder.LITTLE_ENDIAN).asShortBuffer()
                ShortArray(sb.remaining()).also { sb.get(it) }
            }
        }
    }

    private fun downmix(pcm: ShortArray, channels: Int): ShortArray {
        if (channels <= 1) return pcm
        val frames = pcm.size / channels
        val out = ShortArray(frames)
        for (f in 0 until frames) {
            var acc = 0
            for (c in 0 until channels) acc += pcm[f * channels + c].toInt()
            out[f] = (acc / channels).toShort()
        }
        return out
    }

    companion object {
        /** Tasa de muestreo de la pista de audio del archivo (0 si no se puede). */
        fun probeRate(path: String): Int {
            val extractor = MediaExtractor()
            return try {
                extractor.setDataSource(path)
                var rate = 0
                for (i in 0 until extractor.trackCount) {
                    val format = extractor.getTrackFormat(i)
                    val mime = format.getString(MediaFormat.KEY_MIME) ?: continue
                    if (mime.startsWith("audio/")) {
                        rate = format.getInteger(MediaFormat.KEY_SAMPLE_RATE)
                        break
                    }
                }
                rate
            } catch (_: Exception) {
                0
            } finally {
                try {
                    extractor.release()
                } catch (_: Exception) {
                }
            }
        }

        /** Bytes PCM16 little-endian (lo que espera el receptor). */
        fun shortsToBytes(samples: ShortArray, count: Int): ByteArray {
            val bytes = ByteArray(count * 2)
            val bb = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
            for (i in 0 until count) bb.putShort(samples[i])
            return bytes
        }

        /** ¿Parece un archivo de audio por su extensión? */
        fun isAudioName(name: String): Boolean {
            val ext = name.substringAfterLast('.', "").lowercase()
            return ext in setOf("mp3", "flac", "m4a", "aac", "ogg", "opus", "wav", "wma")
        }
    }
}

/**
 * Remuestreador lineal con estado (continuo entre bloques).
 *
 * No es un remuestreador de calidad de estudio, pero para el MVP basta: mantiene
 * la tasa media exacta y no introduce artefactos más allá del aliasing propio
 * de la interpolación lineal.
 */
class LinearResampler(private val inRate: Int, private val outRate: Int) {
    private val step = inRate.toDouble() / outRate
    private var baseIndex = 0L  // índice global de input[0]
    private var nextPos = 0.0   // posición global (en muestras de entrada)
    private var prev = 0.0      // última muestra del bloque anterior

    fun process(input: ShortArray): ShortArray {
        if (input.isEmpty()) return ShortArray(0)
        val out = ShortArray(
            (input.size * outRate / inRate + 2).coerceAtLeast(0)
        )
        var n = 0
        val end = baseIndex + input.size - 1
        while (nextPos < end) {
            val local = nextPos - baseIndex
            val i = floor(local).toInt()
            val f = local - i
            val a = if (i < 0) prev else input[i].toDouble()
            val b = if (i + 1 < 0) prev else input[i + 1].toDouble()
            if (n < out.size) {
                out[n++] = (a + (b - a) * f).roundToInt()
                    .coerceIn(-32768, 32767).toShort()
            }
            nextPos += step
        }
        prev = input.last().toDouble()
        baseIndex += input.size
        return out.copyOf(n)
    }
}

/** Archivo local descargado de Drive (para el reproductor). */
fun driveCacheFile(dir: File, id: String, name: String): File {
    val safe = name.replace(Regex("[^A-Za-z0-9._ -]"), "_").takeLast(80)
    return File(dir, "$id-$safe")
}
