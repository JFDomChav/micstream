package com.example.micstream

import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper

data class Profile(
    val name: String,
    val ip: String,
    val port: Int,
    val password: String,
    val preset: String,
)

/** Almacén de perfiles en SQLite (puerto, IP, contraseña, preset). */
class ProfileStore(context: Context) {

    private val helper = DbHelper(context.applicationContext)

    fun list(): List<Profile> {
        val out = mutableListOf<Profile>()
        helper.readableDatabase.query(
            TABLE,
            COLUMNS, null, null, null, null, "$COL_NAME ASC",
        ).use { c ->
            while (c.moveToNext()) out.add(fromCursor(c))
        }
        return out
    }

    fun get(name: String): Profile? {
        helper.readableDatabase.query(
            TABLE, COLUMNS, "$COL_NAME = ?", arrayOf(name), null, null, null,
        ).use { c ->
            return if (c.moveToFirst()) fromCursor(c) else null
        }
    }

    fun save(profile: Profile) {
        val values = ContentValues().apply {
            put(COL_NAME, profile.name)
            put(COL_IP, profile.ip)
            put(COL_PORT, profile.port)
            put(COL_PASSWORD, profile.password)
            put(COL_PRESET, profile.preset)
        }
        val db = helper.writableDatabase
        val updated = db.update(TABLE, values, "$COL_NAME = ?", arrayOf(profile.name))
        if (updated == 0) db.insert(TABLE, null, values)
    }

    fun delete(name: String) {
        helper.writableDatabase.delete(TABLE, "$COL_NAME = ?", arrayOf(name))
    }

    fun clear() {
        helper.writableDatabase.delete(TABLE, null, null)
    }

    private fun fromCursor(c: Cursor): Profile = Profile(
        name = c.getString(c.getColumnIndexOrThrow(COL_NAME)),
        ip = c.getString(c.getColumnIndexOrThrow(COL_IP)),
        port = c.getInt(c.getColumnIndexOrThrow(COL_PORT)),
        password = c.getString(c.getColumnIndexOrThrow(COL_PASSWORD)),
        preset = c.getString(c.getColumnIndexOrThrow(COL_PRESET)),
    )

    private class DbHelper(context: Context) :
        SQLiteOpenHelper(context, DB_NAME, null, VERSION) {

        override fun onCreate(db: SQLiteDatabase) {
            db.execSQL(
                "CREATE TABLE $TABLE (" +
                    "$COL_NAME TEXT PRIMARY KEY, " +
                    "$COL_IP TEXT NOT NULL, " +
                    "$COL_PORT INTEGER NOT NULL, " +
                    "$COL_PASSWORD TEXT NOT NULL, " +
                    "$COL_PRESET TEXT NOT NULL)"
            )
        }

        override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) {
            db.execSQL("DROP TABLE IF EXISTS $TABLE")
            onCreate(db)
        }
    }

    companion object {
        private const val DB_NAME = "profiles.db"
        private const val VERSION = 1
        private const val TABLE = "profiles"
        private const val COL_NAME = "name"
        private const val COL_IP = "ip"
        private const val COL_PORT = "port"
        private const val COL_PASSWORD = "password"
        private const val COL_PRESET = "preset"
        private val COLUMNS = arrayOf(COL_NAME, COL_IP, COL_PORT, COL_PASSWORD, COL_PRESET)
    }
}
