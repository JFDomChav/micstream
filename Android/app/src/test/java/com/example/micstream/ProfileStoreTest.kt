package com.example.micstream

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33])
class ProfileStoreTest {

    private lateinit var store: ProfileStore

    @Before
    fun setup() {
        RuntimeEnvironment.getApplication().deleteDatabase("profiles.db")
        store = ProfileStore(RuntimeEnvironment.getApplication())
    }

    @Test
    fun save_and_list() {
        store.save(Profile("casa", "192.168.1.10", 5004, "clave1", "voz"))
        store.save(Profile("estudio", "192.168.1.20", 5005, "clave2", "musica"))
        val items = store.list()
        assertEquals(2, items.size)
        assertEquals(5004, items.first { it.name == "casa" }.port)
        assertEquals("clave2", items.first { it.name == "estudio" }.password)
    }

    @Test
    fun save_is_upsert_by_name() {
        store.save(Profile("casa", "192.168.1.10", 5004, "clave1", "voz"))
        store.save(Profile("casa", "192.168.1.99", 6000, "claveNueva", "musica"))
        assertEquals(1, store.list().size)
        val p = store.get("casa")
        assertEquals(6000, p!!.port)
        assertEquals("192.168.1.99", p.ip)
        assertEquals("musica", p.preset)
    }

    @Test
    fun get_missing_returns_null() {
        assertNull(store.get("noexiste"))
    }

    @Test
    fun delete_removes_profile() {
        store.save(Profile("a", "1.1.1.1", 5004, "p", "voz"))
        store.save(Profile("b", "2.2.2.2", 5004, "p", "voz"))
        store.delete("a")
        val names = store.list().map { it.name }
        assertTrue(names == listOf("b"))
    }

    @Test
    fun persists_across_instances() {
        store.save(Profile("casa", "10.0.0.5", 7000, "pw", "voz"))
        // Nueva instancia sobre la misma base
        val store2 = ProfileStore(RuntimeEnvironment.getApplication())
        assertEquals(7000, store2.get("casa")!!.port)
    }

    @Test
    fun clear_removes_all() {
        store.save(Profile("a", "1.1.1.1", 5004, "p", "voz"))
        store.save(Profile("b", "2.2.2.2", 5004, "p", "voz"))
        store.clear()
        assertEquals(0, store.list().size)
    }
}
