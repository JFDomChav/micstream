package com.example.micstream

import android.widget.TextView
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowLooper

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33])
class MainActivityTest {

    @Before
    fun reset() {
        StreamState.reset()
        ShadowLooper.idleMainLooper()
    }

    @After
    fun teardown() {
        StreamState.reset()
        ShadowLooper.idleMainLooper()
    }

    private fun startConfig() = StreamConfig("192.168.1.10", 5004, "clave", "equilibrado")

    @Test
    fun button_reflects_streaming_on_create() {
        // La Activity se recrea mientras el servicio sigue transmitiendo: el
        // botón debe decir "Detener", no "Iniciar".
        StreamState.requestStart(startConfig())
        StreamState.markStarted()
        val activity = Robolectric.buildActivity(MainActivity::class.java).create().get()
        val btn = activity.findViewById<TextView>(R.id.toggleLabel)
        assertEquals("Detener", btn.text.toString())
    }

    @Test
    fun button_updates_when_state_changes_from_service() {
        val activity = Robolectric.buildActivity(MainActivity::class.java).setup().get()
        val btn = activity.findViewById<TextView>(R.id.toggleLabel)
        assertEquals("Transmitir", btn.text.toString())

        // El servicio arranca (p. ej. tras reinicio del proceso).
        StreamState.requestStart(startConfig())
        StreamState.markStarted()
        ShadowLooper.idleMainLooper()
        assertEquals("Detener", btn.text.toString())

        // El servicio se detiene por su cuenta.
        StreamState.markIdle()
        ShadowLooper.idleMainLooper()
        assertEquals("Transmitir", btn.text.toString())
    }
}
