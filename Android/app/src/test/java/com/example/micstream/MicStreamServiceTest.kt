package com.example.micstream

import android.app.Notification
import android.app.NotificationManager
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowLooper

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33])
class MicStreamServiceTest {

    private class FakeService : MicStreamService() {
        var startedConfig: StreamConfig? = null
        var stopped = false
        var startCount = 0

        override fun createEngine(config: StreamConfig): StreamingEngine {
            return object : StreamingEngine(applicationContext, config) {
                override fun start() {
                    startCount++
                    startedConfig = config
                }

                override fun stop() {
                    stopped = true
                }
            }
        }
    }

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

    private fun startIntent(): android.content.Intent =
        MicStreamService.startIntent(
            RuntimeEnvironment.getApplication(),
            StreamConfig("192.168.1.10", 5004, "clave", "equilibrado"),
        )

    private fun newService(): FakeService =
        Robolectric.buildService(FakeService::class.java).create().get()

    @Test
    fun start_postsPersistentNotification_andStartsEngine() {
        val service = newService()
        service.onStartCommand(startIntent(), 0, 0)
        ShadowLooper.idleMainLooper()

        val nm = service.getSystemService(NotificationManager::class.java) as NotificationManager
        val active = nm.activeNotifications.single { it.id == MicStreamService.NOTIF_ID }
        val notif = active.notification

        assertEquals(
            "La aplicación está transmitiendo audio",
            notif.extras.getCharSequence(Notification.EXTRA_TEXT).toString(),
        )
        assertTrue(notif.flags and Notification.FLAG_ONGOING_EVENT != 0)
        assertTrue(StreamState.isStreaming())
        assertEquals("192.168.1.10", service.startedConfig?.ip)
        assertEquals("equilibrado", service.startedConfig?.presetKey)
        assertEquals(1, service.startCount)
    }

    @Test
    fun start_isIdempotent_forSameConfig() {
        val service = newService()
        service.onStartCommand(startIntent(), 0, 0)
        ShadowLooper.idleMainLooper()
        service.onStartCommand(startIntent(), 0, 0)
        ShadowLooper.idleMainLooper()
        assertEquals(1, service.startCount)
        assertTrue(StreamState.isStreaming())
    }

    @Test
    fun notification_isOngoing_andNotClearable() {
        val service = newService()
        service.onStartCommand(startIntent(), 0, 0)
        ShadowLooper.idleMainLooper()

        val nm = service.getSystemService(NotificationManager::class.java) as NotificationManager
        val notif = nm.activeNotifications.single { it.id == MicStreamService.NOTIF_ID }.notification
        // La propiedad "ongoing" es la que impide que el usuario la deslice/quite.
        assertTrue(notif.flags and Notification.FLAG_ONGOING_EVENT != 0)
    }

    @Test
    fun config_isPersisted_andRestoredOnSystemRestart() {
        val ctx = RuntimeEnvironment.getApplication()
        val s1 = newService()
        s1.onStartCommand(startIntent(), 0, 0)
        ShadowLooper.idleMainLooper()
        assertEquals("192.168.1.10", s1.startedConfig?.ip)

        // Simula muerte del proceso: se pierde la RAM, se conservan los prefs
        StreamState.reset()
        val s2 = newService()
        s2.onStartCommand(null, 0, 0)
        ShadowLooper.idleMainLooper()
        assertEquals("192.168.1.10", s2.startedConfig?.ip)
        assertEquals(5004, s2.startedConfig?.port)
        assertEquals("clave", s2.startedConfig?.password)
        assertEquals("equilibrado", s2.startedConfig?.presetKey)
        assertTrue(StreamState.isStreaming())
    }

    @Test
    fun stop_stopsEngine_andClearsStreamState() {
        val service = newService()
        service.onStartCommand(startIntent(), 0, 0)
        ShadowLooper.idleMainLooper()
        assertTrue(StreamState.isStreaming())

        service.onStartCommand(
            MicStreamService.stopIntent(RuntimeEnvironment.getApplication()), 0, 0,
        )
        ShadowLooper.idleMainLooper()

        assertTrue(service.stopped)
        assertFalse(StreamState.isStreaming())
        assertEquals(StreamState.State.IDLE, StreamState.state)
    }

    @Test
    fun rapid_start_stop_start_ends_streaming() {
        // El caso reportado: iniciar, detener y reiniciar rápido.
        val service = newService()
        val stopIntent = MicStreamService.stopIntent(RuntimeEnvironment.getApplication())

        service.onStartCommand(startIntent(), 0, 0)
        ShadowLooper.idleMainLooper()
        service.onStartCommand(stopIntent, 0, 0)
        service.onStartCommand(startIntent(), 0, 0)
        ShadowLooper.idleMainLooper()

        assertTrue("tras stop+start debe quedar transmitiendo", StreamState.isStreaming())
        assertEquals(StreamState.State.STREAMING, StreamState.state)
        assertEquals(2, service.startCount)
    }
}
