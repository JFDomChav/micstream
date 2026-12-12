package com.example.micstream

import android.media.MediaCodec
import android.media.MediaFormat

/**
 * Codificador Opus vía MediaCodec (audio/opus). Recibe PCM16 (por chunks) y
 * entrega frames Opus por callback. Si el dispositivo no tiene encoder Opus,
 * `start()` devuelve false y el emisor usa PCM como fallback.
 *
 * La lógica de acumulación (`nextFrame`) es pura para poder probarla en JVM.
 */
class OpusEncoder(
    private val sampleRate: Int,
    private val channels: Int,
    private val bitRate: Int,
    private val frameMs: Int,
    private val onFrame: (ByteArray) -> Unit,
) {
    private var codec: MediaCodec? = null
    private var accumulator = ByteArray(0)
    private var closed = false

    val frameBytes: Int get() = sampleRate * channels * 2 * frameMs / 1000

    fun start(): Boolean {
        return try {
            val fmt = MediaFormat.createAudioFormat("audio/opus", sampleRate, channels).apply {
                setInteger(MediaFormat.KEY_BIT_RATE, bitRate)
            }
            val c = MediaCodec.createEncoderByType("audio/opus")
            c.configure(fmt, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            c.start()
            codec = c
            true
        } catch (e: Exception) {
            try {
                codec?.release()
            } catch (_: Exception) {
            }
            codec = null
            false
        }
    }

    fun push(pcm: ByteArray) {
        if (closed) return
        var acc = accumulator + pcm
        while (true) {
            val (frame, rest) = nextFrame(acc, frameBytes)
            if (frame == null) break
            // Si no hay buffer de entrada disponible AHORA, se conserva el
            // frame (y el resto) para el próximo push: NUNCA se descarta audio,
            // porque descartar reduce el ritmo real y provoca underruns/zumbido
            // en el receptor.
            if (!feed(frame)) break
            acc = rest
        }
        accumulator = capBacklog(acc)
        codec?.let { drain(it) }
    }

    /** Encola un frame. Devuelve true si se aceptó; false si no hay buffer. */
    private fun feed(pcm: ByteArray): Boolean {
        val c = codec ?: return false
        return try {
            val inIdx = c.dequeueInputBuffer(10_000)
            if (inIdx < 0) return false
            val inBuf = c.getInputBuffer(inIdx) ?: return false
            inBuf.clear()
            inBuf.put(pcm)
            c.queueInputBuffer(inIdx, 0, pcm.size, System.nanoTime() / 1000, 0)
            true
        } catch (_: Exception) {
            false
        }
    }

    /** Acota el backlog pendiente (evita crecer sin límite si el encoder no da
     * abasto); descarta lo más antiguo solo como último recurso. */
    private fun capBacklog(acc: ByteArray): ByteArray =
        trimBacklog(acc, frameBytes, MAX_BACKLOG_FRAMES)

    private fun drain(c: MediaCodec) {
        val info = MediaCodec.BufferInfo()
        while (true) {
            val outIdx = c.dequeueOutputBuffer(info, 0)
            if (outIdx == MediaCodec.INFO_TRY_AGAIN_LATER) break
            if (outIdx >= 0) {
                val outBuf = c.getOutputBuffer(outIdx) ?: break
                if (info.size > 0 && info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG == 0) {
                    val frame = ByteArray(info.size)
                    outBuf.position(info.offset)
                    outBuf.limit(info.offset + info.size)
                    outBuf.get(frame)
                    onFrame(frame)
                }
                c.releaseOutputBuffer(outIdx, false)
            }
        }
    }

    fun close() {
        if (closed) return
        closed = true
        try {
            codec?.stop()
        } catch (_: Exception) {
        }
        try {
            codec?.release()
        } catch (_: Exception) {
        }
        codec = null
        accumulator = ByteArray(0)
    }

    companion object {
        /** Tope del backlog de PCM pendiente del encoder (~400 ms a 20 ms/frame). */
        const val MAX_BACKLOG_FRAMES = 20

        /** Acota `acc` a `maxFrames` frames, descartando los más antiguos.
         * Pura para tests. */
        fun trimBacklog(acc: ByteArray, frameBytes: Int, maxFrames: Int): ByteArray {
            if (frameBytes <= 0 || maxFrames <= 0) return acc
            val maxBytes = frameBytes * maxFrames
            if (acc.size <= maxBytes) return acc
            val frames = acc.size / frameBytes
            val drop = (frames - maxFrames).coerceAtLeast(0) * frameBytes
            return if (drop > 0) acc.copyOfRange(drop, acc.size) else acc
        }

        /** Divide el acumulador en (frame de frameBytes, resto). Pura para tests. */
        fun nextFrame(accumulator: ByteArray, frameBytes: Int): Pair<ByteArray?, ByteArray> {
            if (frameBytes <= 0 || accumulator.size < frameBytes) {
                return null to accumulator
            }
            val frame = accumulator.copyOfRange(0, frameBytes)
            val rest = accumulator.copyOfRange(frameBytes, accumulator.size)
            return frame to rest
        }
    }
}
