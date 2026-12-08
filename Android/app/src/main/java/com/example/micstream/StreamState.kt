package com.example.micstream

import java.util.concurrent.CopyOnWriteArrayList

/**
 * Máquina de estados de la transmisión, persistida en RAM (singleton del
 * proceso). Es la única fuente de verdad para la UI y el servicio; vive fuera
 * del ciclo de vida de Activity/Servicio, por lo que no se pierde al recrear
 * la Activity ni al detener/arrancar el servicio.
 *
 * Transiciones:
 *   IDLE --requestStart--> STARTING --markStarted--> STREAMING
 *   STREAMING/STARTING --requestStop--> STOPPING --markIdle--> IDLE
 *   (requestStart y requestStop son idempotentes)
 *
 * La UI se suscribe con [addListener]/[removeListener] para reflejar SIEMPRE el
 * estado real, aunque el cambio venga del servicio (arranque tras reinicio,
 * fallo, etc.) y no de un clic del usuario.
 */
object StreamState {

    enum class State { IDLE, STARTING, STREAMING, STOPPING }

    @Volatile
    var state: State = State.IDLE
        private set

    @Volatile
    var config: StreamConfig? = null
        private set

    /** Estadísticas de diagnóstico del emisor (solo mientras transmite). */
    @Volatile
    var senderStats: SenderStats? = null

    /** Reproducción de archivo pausada por el usuario. */
    @Volatile
    var paused: Boolean = false

    /** La canción terminó: la UI detiene la transmisión. */
    @Volatile
    var fileFinished: Boolean = false

    private val listeners = CopyOnWriteArrayList<() -> Unit>()

    /** Registra un observador; se notifica en cada cambio de estado/config. */
    fun addListener(listener: () -> Unit) {
        listeners.addIfAbsent(listener)
    }

    fun removeListener(listener: () -> Unit) {
        listeners.remove(listener)
    }

    private fun notifyListeners() {
        for (listener in listeners) {
            try {
                listener()
            } catch (_: Exception) {
                // Un observador que falla no debe romper la máquina de estados.
            }
        }
    }

    /** Pide iniciar. Idempotente: si ya está en curso, solo actualiza la config. */
    fun requestStart(cfg: StreamConfig) {
        var changed = false
        synchronized(this) {
            config = cfg
            paused = false
            fileFinished = false
            if (state == State.IDLE || state == State.STOPPING) {
                state = State.STARTING
                changed = true
            }
        }
        notifyListeners()
    }

    /** Pide detener. No-op si ya está detenido. */
    fun requestStop() {
        var changed = false
        synchronized(this) {
            if (state == State.STREAMING || state == State.STARTING) {
                state = State.STOPPING
                changed = true
            }
        }
        if (changed) notifyListeners()
    }

    /** El motor arrancó correctamente. */
    fun markStarted() {
        var changed = false
        synchronized(this) {
            if (state == State.STARTING) {
                state = State.STREAMING
                changed = true
            }
        }
        if (changed) notifyListeners()
    }

    /** El motor se detuvo / falló. */
    fun markIdle() {
        var changed = false
        synchronized(this) {
            if (state != State.IDLE || config != null) {
                state = State.IDLE
                config = null
                paused = false
                fileFinished = false
                changed = true
            }
        }
        if (changed) notifyListeners()
    }

    fun isStreaming(): Boolean =
        state == State.STREAMING || state == State.STARTING

    /** Solo para tests: reinicia la máquina como en un proceso nuevo. */
    fun reset() {
        synchronized(this) {
            state = State.IDLE
            config = null
            senderStats = null
        }
        notifyListeners()
    }
}
