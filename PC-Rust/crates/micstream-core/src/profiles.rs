//! Perfiles de conexión en SQLite. Esquema compatible con `PC/profiles.py`.

use std::path::Path;

use rusqlite::{params, Connection};

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS profiles (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT NOT NULL UNIQUE,
    ip         TEXT NOT NULL DEFAULT '',
    port       INTEGER NOT NULL,
    password   TEXT NOT NULL,
    device     TEXT NOT NULL DEFAULT '',
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: i64,
    pub name: String,
    pub ip: String,
    pub port: u16,
    pub password: String,
    pub device: String,
}

fn connect(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.execute(SCHEMA, [])?;
    Ok(conn)
}

fn row_to_profile(row: &rusqlite::Row<'_>) -> rusqlite::Result<Profile> {
    Ok(Profile {
        id: row.get(0)?,
        name: row.get(1)?,
        ip: row.get(2)?,
        port: row.get::<_, i64>(3)? as u16,
        password: row.get(4)?,
        device: row.get(5)?,
    })
}

pub fn list_profiles(path: &Path) -> rusqlite::Result<Vec<Profile>> {
    let conn = connect(path)?;
    let mut stmt =
        conn.prepare("SELECT id, name, ip, port, password, device FROM profiles ORDER BY name")?;
    let rows = stmt.query_map([], row_to_profile)?;
    rows.collect()
}

pub fn get_profile(path: &Path, name: &str) -> rusqlite::Result<Option<Profile>> {
    let conn = connect(path)?;
    let mut stmt =
        conn.prepare("SELECT id, name, ip, port, password, device FROM profiles WHERE name = ?1")?;
    let mut rows = stmt.query_map(params![name], row_to_profile)?;
    rows.next().transpose()
}

pub fn save_profile(
    path: &Path,
    name: &str,
    ip: &str,
    port: u16,
    password: &str,
    device: &str,
) -> rusqlite::Result<()> {
    let conn = connect(path)?;
    conn.execute(
        r#"
        INSERT INTO profiles (name, ip, port, password, device)
        VALUES (?1, ?2, ?3, ?4, ?5)
        ON CONFLICT(name) DO UPDATE SET
            ip = excluded.ip,
            port = excluded.port,
            password = excluded.password,
            device = excluded.device,
            updated_at = datetime('now')
        "#,
        params![name, ip, port as i64, password, device],
    )?;
    Ok(())
}

pub fn delete_profile(path: &Path, name: &str) -> rusqlite::Result<()> {
    let conn = connect(path)?;
    conn.execute("DELETE FROM profiles WHERE name = ?1", params![name])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crud_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profiles.db");
        save_profile(
            &path,
            "casa",
            "192.168.1.10",
            5004,
            "secreto",
            "CABLE Input",
        )
        .unwrap();
        let list = list_profiles(&path).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "casa");
        assert_eq!(list[0].port, 5004);
        assert_eq!(
            get_profile(&path, "casa").unwrap().unwrap().password,
            "secreto"
        );

        save_profile(&path, "casa", "10.0.0.2", 5005, "otra", "Altavoces").unwrap();
        let p = get_profile(&path, "casa").unwrap().unwrap();
        assert_eq!(p.ip, "10.0.0.2");
        assert_eq!(p.port, 5005);
        assert_eq!(p.password, "otra");

        delete_profile(&path, "casa").unwrap();
        assert!(list_profiles(&path).unwrap().is_empty());
    }
}
