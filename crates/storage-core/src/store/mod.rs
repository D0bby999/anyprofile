// SPDX-License-Identifier: AGPL-3.0-or-later

pub mod merge;
pub mod migrations;
pub mod models;
pub mod queries;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OptionalExtension, params};
use unicode_normalization::UnicodeNormalization;

use crate::error::{Result, StorageError};
use crate::secrets::chmod_private_file;

pub use models::*;

pub const SETTING_ON_OPEN: &str = "on_open";
pub const SETTING_PROFILE_ORDER: &str = "profile_order";
pub const SETTING_MAX_CONCURRENT_LAUNCHES: &str = "max_concurrent_launches";
pub const SETTING_AGENT_MUTE_AUDIO: &str = "agent_mute_audio";
pub const MAX_SESSIONS: i32 = 50;
const KEEP_DAILY: usize = 7;

pub struct Store {
    pub(crate) conn: Mutex<Connection>,
}

impl Store {
    pub fn open(path: impl AsRef<Path>, backup_dir: impl AsRef<Path>) -> Result<Self> {
        Self::open_up_to(path, backup_dir, i32::MAX)
    }

    pub fn open_up_to(
        path: impl AsRef<Path>,
        backup_dir: impl AsRef<Path>,
        max_ver: i32,
    ) -> Result<Self> {
        let path = path.as_ref();
        let existed = path.exists();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        register_fold_fn(&conn)?;

        let store = Self {
            conn: Mutex::new(conn),
        };
        store.migrate(backup_dir.as_ref(), existed, max_ver)?;

        for suffix in ["", "-wal", "-shm"] {
            let mut p = path.as_os_str().to_os_string();
            p.push(suffix);
            let pb = PathBuf::from(p);
            if pb.exists() {
                chmod_private_file(&pb)?;
            }
        }
        Ok(store)
    }

    pub fn schema_version(&self) -> Result<i32> {
        let conn = self.conn.lock().unwrap();
        let v: i32 = conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_version",
            [],
            |r| r.get(0),
        )?;
        Ok(v)
    }

    pub fn copy_to(&self, dest: impl AsRef<Path>) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let dest_str = dest.as_ref().to_string_lossy().into_owned();
        conn.execute("VACUUM INTO ?", params![dest_str])?;
        Ok(())
    }

    pub fn backup_daily(&self, dir: impl AsRef<Path>, now_ts: DateTime<Utc>) -> Result<()> {
        let dir = dir.as_ref();
        fs::create_dir_all(dir)?;
        let fname = format!("daily-{}.db", now_ts.format("%Y%m%d"));
        let path = dir.join(&fname);
        if path.exists() {
            return Ok(());
        }
        self.copy_to(&path)?;
        chmod_private_file(&path)?;

        let mut all: Vec<PathBuf> = fs::read_dir(dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("daily-") && n.ends_with(".db"))
            })
            .collect();
        all.sort();
        while all.len() > KEEP_DAILY {
            let oldest = all.remove(0);
            fs::remove_file(oldest)?;
        }
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Result<String> {
        let conn = self.conn.lock().unwrap();
        let val: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?",
                params![key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(val.unwrap_or_default())
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?, ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    fn migrate(&self, backup_dir: &Path, existed: bool, max_ver: i32) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        conn.execute(
            "CREATE TABLE IF NOT EXISTS schema_version (version INTEGER NOT NULL)",
            [],
        )?;
        let cur: i32 = conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_version",
            [],
            |r| r.get(0),
        )?;

        if cur > 0 && cur < 22 && max_ver >= 21 && max_ver > cur {
            if cur < 21 {
                let unknown: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM profiles
                     WHERE (engine = 'apostate' OR persona_id IN ('apostate-macos', 'apostate-windows'))
                       AND NOT (engine = 'apostate' AND engine_version = '0.5.1'
                                AND persona_id IN ('apostate-macos', 'apostate-windows'))",
                    [],
                    |r| r.get(0),
                )?;
                if unknown > 0 {
                    return Err(StorageError::LegacyEngineMigrationBlocked);
                }
            } else {
                let mut legacy: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM profiles
                     WHERE engine = 'apostate' OR persona_id IN ('apostate-macos', 'apostate-windows')",
                    [],
                    |r| r.get(0),
                )?;
                if cur >= 2 {
                    let c: i64 = conn.query_row(
                        "SELECT COUNT(*) FROM settings WHERE key = 'default_engine' AND value = 'apostate'",
                        [],
                        |r| r.get(0),
                    )?;
                    legacy += c;
                }
                if cur >= 19 {
                    let c: i64 = conn.query_row(
                        "SELECT COUNT(*) FROM templates WHERE engine = 'apostate'",
                        [],
                        |r| r.get(0),
                    )?;
                    legacy += c;
                }
                if legacy > 0 {
                    return Err(StorageError::LegacyEngineMigrationBlocked);
                }
            }
        }

        let mut backed_up = false;
        for (idx, &(ver, name, body)) in migrations::MIGRATIONS.iter().enumerate() {
            if ver != (idx as i32) + 1 {
                return Err(StorageError::Other(format!(
                    "migration {name}: numbers must be contiguous from 1"
                )));
            }
            if ver <= cur {
                continue;
            }
            if ver > max_ver {
                break;
            }
            if existed && !backed_up {
                backup_before_migration(&conn, backup_dir, cur)?;
                backed_up = true;
            }
            apply_migration(&mut conn, name, ver, body)?;
        }
        Ok(())
    }
}

fn backup_before_migration(conn: &Connection, dir: &Path, ver: i32) -> Result<()> {
    fs::create_dir_all(dir)?;
    let ts = Utc::now().format("%Y%m%d-%H%M%S");
    let pid = std::process::id();
    let tmp = dir.join(format!("anyprofile-v{ver}-{ts}-{pid}.tmp"));
    let final_path = dir.join(format!("anyprofile-v{ver}-{ts}-{pid}.db"));
    let _ = fs::remove_file(&tmp);
    conn.execute("VACUUM INTO ?", params![tmp.to_string_lossy().as_ref()])?;
    chmod_private_file(&tmp)?;
    fs::rename(&tmp, &final_path)?;
    Ok(())
}

fn apply_migration(conn: &mut Connection, name: &str, ver: i32, body: &str) -> Result<()> {
    let no_fk = body.contains("-- pragma:no-foreign-keys");
    if no_fk {
        conn.pragma_update(None, "foreign_keys", false)?;
    }

    let res = (|| -> Result<()> {
        let tx = conn.transaction()?;
        tx.execute_batch(body)
            .map_err(|e| StorageError::Other(format!("migration {name}: {e}")))?;
        tx.execute("INSERT INTO schema_version (version) VALUES (?)", params![ver])?;
        tx.commit()?;
        Ok(())
    })();

    if no_fk {
        let _ = conn.pragma_update(None, "foreign_keys", true);
    }
    res?;

    if no_fk {
        let bad: Option<String> = conn
            .query_row("PRAGMA foreign_key_check", [], |r| r.get::<_, String>(0))
            .optional()?;
        if let Some(table) = bad {
            return Err(StorageError::Other(format!(
                "migration {name}: foreign key mismatch on {table}"
            )));
        }
    }
    Ok(())
}

pub fn fold_search(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.nfd() {
        if is_mark(ch) {
            continue;
        }
        match ch {
            'đ' | 'Đ' => out.push('d'),
            _ => {
                for lc in ch.to_lowercase() {
                    out.push(lc);
                }
            }
        }
    }
    out
}

fn is_mark(c: char) -> bool {
    // Strip Unicode combining marks (Mn/Mc/Me) after NFD decomposition, matching Go unicode.Is(unicode.M, r).
    matches!(
        c as u32,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
    )
}

fn register_fold_fn(conn: &Connection) -> Result<()> {
    conn.create_scalar_function(
        "anyprofile_fold",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let val = ctx.get_raw(0);
            match val.as_str() {
                Ok(s) => Ok(fold_search(s)),
                Err(_) => Ok(String::new()),
            }
        },
    )?;
    Ok(())
}

pub(crate) fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub(crate) fn null_str(s: &str) -> Option<&str> {
    if s.is_empty() { None } else { Some(s) }
}

pub(crate) fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

pub(crate) fn normal_sites(ids: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for id in ids {
        if !id.is_empty() && id != "other" && !out.iter().any(|x| x == id) {
            out.push(id.clone());
        }
    }
    if out.is_empty() {
        out.push("other".to_string());
    }
    out
}

pub(crate) fn tags_json(tags: &[String]) -> String {
    serde_json::to_string(tags).unwrap_or_else(|_| "[]".to_string())
}

pub(crate) fn affected(n: usize) -> Result<()> {
    if n == 0 {
        Err(StorageError::NotFound)
    } else {
        Ok(())
    }
}
