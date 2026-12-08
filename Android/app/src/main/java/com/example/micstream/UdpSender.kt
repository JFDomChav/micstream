package com.example.micstream

import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.net.SocketTimeoutException
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Envío de audio UDP con dos sockets independientes (diseño sólido, sin fugas):
 *
 * - `audioSocket`: envía los paquetes de audio al PC (puerto efímero).
 * - `fbSocket`: recibe el feedback del receptor en un puerto dedicado que se
 *   anuncia en la cabecera de cada paquete (`fb_port`).
 *
 * Al ser sockets distintos, el `send()` del hilo de captura nunca compite con
 * el `receive()` del hilo de feedback (en Java ambos se bloquean con el mismo
 * monitor si comparten socket), evitando el bloqueo que retrasaba la captura.
 *
 * Redundancia automática: si el feedback indica pérdida >= umbral, cada envío
 * incluye además el frame anterior (redundancia entre frames, espaciada ~un
 * chunk). El receptor deduplica por seq si ambos llegan.
 *
 * Diagnóstico: `stats` mide la duración de cada envío y el RTT del ciclo
 * audio->feedback (el receptor devuelve el `seq` del último paquete recibido).
 */
class UdpSender {
    private var audioSocket: DatagramSocket? = null
    private var fbSocket: DatagramSocket? = null
    private var address: InetAddress? = null
    private var port: Int = 0
    private val duplicate = AtomicBoolean(false)
    private val running = AtomicBoolean(false)
    private var fbThread: Thread? = null

    val stats = SenderStats()

    /** Puerto UDP local donde este emisor recibe el feedback. */
    val fbPort: Int get() = fbSocket?.localPort ?: 0

    val isDuplicating: Boolean get() = duplicate.get()

    // seq -> momento (µs, System.nanoTime) en que se encoló el paquete para
    // enviar; sirve para medir el RTT del ciclo audio->feedback.
    private val seqSentUs = ConcurrentHashMap<Int, Long>()

    // Último paquete enviado, para la redundancia entre frames (ver send()).
    @Volatile private var previousPacket: ByteArray? = null

    fun configure(ip: String, port: Int) {
        this.address = InetAddress.getByName(ip)
        this.port = port
    }

    fun open() {
        if (audioSocket == null) {
            audioSocket = DatagramSocket()
            // Socket dedicado de feedback en un puerto efímero (autodescriptivo:
            // el receptor aprende el puerto por la cabecera de cada paquete).
            fbSocket = DatagramSocket()
            startFeedback(fbSocket!!)
        }
    }

    /** Envía un paquete de audio (envío secuencial desde el hilo de captura). */
    fun send(packet: ByteArray, seq: Long) {
        val sock = audioSocket ?: return
        val addr = address ?: return
        seqSentUs[seq.toInt()] = System.nanoTime() / 1000
        pruneSeqMap()
        val datagram = DatagramPacket(packet, packet.size, addr, port)
        val t0 = System.nanoTime()
        try {
            sock.send(datagram)
            if (duplicate.get()) {
                // Redundancia ENTRE frames: reenviar el frame anterior (llega
                // espaciado ~un chunk) cubre mejor una pérdida puntual que
                // repetir el mismo datagrama al instante. El receptor deduplica
                // por seq si ambos llegan.
                previousPacket?.let { prev ->
                    sock.send(DatagramPacket(prev, prev.size, addr, port))
                }
            }
        } finally {
            stats.recordSend((System.nanoTime() - t0) / 1000)
        }
        previousPacket = packet
    }

    fun close() {
        running.set(false)
        fbThread?.interrupt()
        try {
            fbThread?.join(500)
        } catch (_: InterruptedException) {
        }
        fbThread = null
        audioSocket?.close()
        audioSocket = null
        fbSocket?.close()
        fbSocket = null
        duplicate.set(false)
        previousPacket = null
        seqSentUs.clear()
    }

    private fun startFeedback(sock: DatagramSocket) {
        running.set(true)
        fbThread = Thread({
            val buf = ByteArray(64)
            while (running.get()) {
                try {
                    sock.soTimeout = 1000
                    val p = DatagramPacket(buf, buf.size)
                    sock.receive(p)
                    val feedback = parseFeedback(buf, p.length) ?: continue
                    val nowUs = System.nanoTime() / 1000
                    duplicate.set(feedback.lossBp >= DUPLICATE_THRESHOLD_BP)
                    stats.duplicating = duplicate.get()
                    // RTT del ciclo: mandé ese seq y ahora llega su feedback.
                    val sendUs = seqSentUs[feedback.echoSeq]
                    val rttUs = if (sendUs != null && nowUs > sendUs) nowUs - sendUs else 0L
                    stats.recordFeedback(rttUs, feedback.lossBp, nowUs)
                } catch (e: SocketTimeoutException) {
                    // Sin feedback este ciclo: mantener el estado actual.
                } catch (e: InterruptedException) {
                    break
                } catch (e: Exception) {
                    break
                }
            }
        }, "UdpFeedback").also { it.start() }
    }

    /** Evita que el mapa seq->send_us crezca sin límite (antifugas de memoria). */
    private fun pruneSeqMap() {
        if (seqSentUs.size <= MAX_TRACKED_SEQS) return
        val cutoffUs = System.nanoTime() / 1000 - TRACK_WINDOW_US
        seqSentUs.entries.removeAll { it.value < cutoffUs }
        if (seqSentUs.size > MAX_TRACKED_SEQS) {
            seqSentUs.clear()
        }
    }

    data class Feedback(val lossBp: Int, val echoSeq: Int)

    companion object {
        /** Pérdida a partir de la cual se duplica el envío (2 %). */
        const val DUPLICATE_THRESHOLD_BP: Int = 200

        const val FEEDBACK_SIZE: Int = 12

        // Ventana de seguimiento de seq para el RTT (µs) y tope de entradas.
        private const val TRACK_WINDOW_US = 30_000_000L
        private const val MAX_TRACKED_SEQS = 12_000

        const val FEEDBACK_MAGIC_0: Byte = 'M'.code.toByte()
        const val FEEDBACK_MAGIC_1: Byte = 'S'.code.toByte()
        const val FEEDBACK_MAGIC_2: Byte = 'F'.code.toByte()
        const val FEEDBACK_MAGIC_3: Byte = 'B'.code.toByte()

        /** Interpreta un datagrama de feedback; devuelve null si no es válido. */
        fun parseFeedback(data: ByteArray, length: Int): Feedback? {
            if (length < FEEDBACK_SIZE) return null
            if (data[0] != FEEDBACK_MAGIC_0 || data[1] != FEEDBACK_MAGIC_1 ||
                data[2] != FEEDBACK_MAGIC_2 || data[3] != FEEDBACK_MAGIC_3
            ) {
                return null
            }
            val lossBp = ((data[4].toInt() and 0xFF) shl 24) or
                ((data[5].toInt() and 0xFF) shl 16) or
                ((data[6].toInt() and 0xFF) shl 8) or
                (data[7].toInt() and 0xFF)
            val echoSeq = ((data[8].toInt() and 0xFF) shl 24) or
                ((data[9].toInt() and 0xFF) shl 16) or
                ((data[10].toInt() and 0xFF) shl 8) or
                (data[11].toInt() and 0xFF)
            return Feedback(lossBp, echoSeq)
        }
    }
}
