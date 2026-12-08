package com.example.micstream

import android.media.MediaRecorder
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33])
class AudioCapturerTest {

    @Test
    fun pickSource_prefers_unprocessed() {
        // minSdk=26: siempre se usa UNPROCESSED para evitar el DSP del sistema.
        assertEquals(MediaRecorder.AudioSource.UNPROCESSED, AudioCapturer.pickSource())
    }

    @Test
    fun buffer_size_prefers_16_chunks_and_respects_minimum() {
        // Música 5 ms @44.1 kHz: chunkBytes = 220*2 = 440 -> 440*16 = 7040.
        assertEquals(7040, AudioCapturer.bufferSize(44100, 440, 0))
        // Nunca por debajo del mínimo que exige el sistema.
        assertEquals(4096, AudioCapturer.bufferSize(44100, 220, 4096))
    }
}
