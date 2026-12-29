// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};
use serde::Deserialize;
use serde_json::Value;

use crate::error::{Result, StorageError};
use crate::store::models::*;
use crate::store::{
    MAX_SESSIONS, Store, affected, fold_search, like_escape, normal_sites, now_rfc3339, null_str,
    tags_json,
};

const PROFILE_COLS: &str = "id, name, engine, engine_version, persona_id, seed_hex, platform,
    COALESCE(proxy_id, ''), timezone, languages, ui_locale, lat, lon, sites, start_url,
    notes, tags, cdp_next_launch, pinned, created_at, updated_at, COALESCE(last_open_at, ''),
    COALESCE(deleted_at, ''), serial,
    fp_verdict, fp_diff, fp_checked_at, engine_meta, fp_baseline, COALESCE(folder_id, '')";

const PROXY_COLS: &str = "id, label, scheme, host, port, username, COALESCE(exit_ip, ''),
    COALESCE(country, ''), COALESCE(timezone, ''), lat, lon, rotating, COALESCE(checked_at, ''),
    created_at, note, expires_on, exit_ip6, timezone6, failed_at";

const SESSION_COLS: &str = "id, profile_id, engine, engine_version, proxy_id, started_at,
    stopped_at, exit_ip, exit_country, exit_tz, exit_error, checks, exit_ip6, exit_tz6";

const SNAPSHOT_COLS: &str = "id, profile_id, created_at, reason, bytes, file";

const TEMPLATE_COLS: &str = "id, name, site, sites, proxy_note, languages, ui_locale,
    engine, start_url, notes, tags, folder_id, created_at, updated_at";

const ACCOUNT_COLS: &str = "site, login, has_password, has_totp, secret_key";

const MOBILE_COLS: &str = "id, name, driver, platform, driver_ref, COALESCE(proxy_id, ''),
    ram_mb, cpus, preset, screen_w, screen_h, density, with_gms, identity_json,
    play_protect_json, image_version, notes, tags, pinned, serial, created_at, updated_at,
    COALESCE(last_open_at, ''), COALESCE(backed_up_at, ''), COALESCE(deleted_at, ''),
    COALESCE(apk_package, '')";

const APK_COLS: &str = "package, label, version_name, version_code, launch_activity,
    orientation, abis_json, file_path, icon_data, device_id, proxy_id, notes, identity_json,
    android_id, shortcut_path, installed_at, last_open_at, deleted_at";

const ID_CHUNK: usize = 400;

fn machine_label(baseline_json: &str) -> String {
    #[derive(Deserialize)]
    struct Base {
        #[serde(default, rename = "webglRenderer")]
        webgl_renderer: String,
        #[serde(default)]
        screen: String,
    }
    let Ok(b) = serde_json::from_str::<Base>(baseline_json) else {
        return String::new();
    };
    let mut gpu = b.webgl_renderer.trim().to_string();
    if let Some((_, after)) = gpu.split_once("Renderer: ") {
        let first = after.split(',').next().unwrap_or(after);
        gpu = first.trim().trim_end_matches(')').to_string();
    }
    if gpu.is_empty() || b.screen.is_empty() {
        return String::new();
    }
    format!("{gpu} · {}", b.screen.replacen('x', "×", 1))
}

fn scan_profile(row: &Row<'_>) -> Result<Profile> {
    let id: String = row.get(0)?;
    let sites_raw: String = row.get(13)?;
    let tags_raw: String = row.get(16)?;
    let fp_diff_raw: String = row.get(25)?;
    let meta_raw: String = row.get(27)?;
    let baseline_raw: String = row.get(28)?;

    let tags: Vec<String> = serde_json::from_str(&tags_raw)
        .map_err(|e| StorageError::Other(format!("profile {id} tags: {e}")))?;
    let sites: Vec<String> = serde_json::from_str(&sites_raw)
        .map_err(|e| StorageError::Other(format!("profile {id} sites: {e}")))?;
    let fp_diff: Vec<String> = serde_json::from_str(&fp_diff_raw)
        .map_err(|e| StorageError::Other(format!("profile {id} fp_diff: {e}")))?;
    let engine_meta: EngineMeta = serde_json::from_str(&meta_raw).unwrap_or_default();

    Ok(Profile {
        id,
        name: row.get(1)?,
        engine: row.get(2)?,
        engine_version: row.get(3)?,
        persona_id: row.get(4)?,
        seed_hex: row.get(5)?,
        platform: row.get(6)?,
        proxy_id: row.get(7)?,
        timezone: row.get(8)?,
        languages: row.get(9)?,
        ui_locale: row.get(10)?,
        lat: row.get(11)?,
        lon: row.get(12)?,
        sites: normal_sites(&sites),
        start_url: row.get(14)?,
        notes: row.get(15)?,
        tags,
        cdp_next_launch: row.get::<_, i32>(17)? != 0,
        pinned: row.get::<_, i32>(18)? != 0,
        created_at: row.get(19)?,
        updated_at: row.get(20)?,
        last_open_at: row.get(21)?,
        deleted_at: row.get(22)?,
        serial: row.get(23)?,
        fp_verdict: row.get(24)?,
        fp_diff,
        fp_checked_at: row.get(26)?,
        engine_meta,
        machine: machine_label(&baseline_raw),
        folder_id: row.get(29)?,
        accounts: Vec::new(),
        extensions: Vec::new(),
    })
}

fn scan_proxy(row: &Row<'_>) -> rusqlite::Result<Proxy> {
    Ok(Proxy {
        id: row.get(0)?,
        label: row.get(1)?,
        scheme: row.get(2)?,
        host: row.get(3)?,
        port: row.get(4)?,
        username: row.get(5)?,
        exit_ip: row.get(6)?,
        country: row.get(7)?,
        timezone: row.get(8)?,
        lat: row.get(9)?,
        lon: row.get(10)?,
        rotating: row.get::<_, i32>(11)? != 0,
        checked_at: row.get(12)?,
        created_at: row.get(13)?,
        note: row.get(14)?,
        expires_on: row.get(15)?,
        exit_ip6: row.get(16)?,
        timezone6: row.get(17)?,
        failed_at: row.get(18)?,
    })
}

fn scan_session(row: &Row<'_>) -> rusqlite::Result<Session> {
    let checks_raw: String = row.get(11)?;
    let checks = serde_json::from_str(&checks_raw).unwrap_or(Value::Array(Vec::new()));
    Ok(Session {
        id: row.get(0)?,
        profile_id: row.get(1)?,
        engine: row.get(2)?,
        engine_version: row.get(3)?,
        proxy_id: row.get(4)?,
        started_at: row.get(5)?,
        stopped_at: row.get(6)?,
        exit_ip: row.get(7)?,
        exit_country: row.get(8)?,
        exit_tz: row.get(9)?,
        exit_error: row.get(10)?,
        checks,
        exit_ip6: row.get(12)?,
        exit_tz6: row.get(13)?,
    })
}

fn scan_snapshot(row: &Row<'_>) -> rusqlite::Result<Snapshot> {
    Ok(Snapshot {
        id: row.get(0)?,
        profile_id: row.get(1)?,
        created_at: row.get(2)?,
        reason: row.get(3)?,
        bytes: row.get(4)?,
        file: row.get(5)?,
    })
}

fn scan_template(row: &Row<'_>) -> rusqlite::Result<Template> {
    let sites_raw: String = row.get(3)?;
    let tags_raw: String = row.get(10)?;
    let sites: Vec<String> = serde_json::from_str(&sites_raw).unwrap_or_default();
    let tags: Vec<String> = serde_json::from_str(&tags_raw).unwrap_or_default();
    Ok(Template {
        id: row.get(0)?,
        name: row.get(1)?,
        site: row.get(2)?,
        sites,
        proxy_note: row.get(4)?,
        languages: row.get(5)?,
        ui_locale: row.get(6)?,
        engine: row.get(7)?,
        start_url: row.get(8)?,
        notes: row.get(9)?,
        tags,
        folder_id: row.get(11)?,
        builtin: false,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}

fn scan_mobile(row: &Row<'_>) -> Result<MobileDevice> {
    let id: String = row.get(0)?;
    let tags_raw: String = row.get(17)?;
    let tags: Vec<String> = serde_json::from_str(&tags_raw)
        .map_err(|e| StorageError::Other(format!("mobile device {id} tags: {e}")))?;
    Ok(MobileDevice {
        id,
        name: row.get(1)?,
        driver: row.get(2)?,
        platform: row.get(3)?,
        driver_ref: row.get(4)?,
        proxy_id: row.get(5)?,
        ram_mb: row.get(6)?,
        cpus: row.get(7)?,
        preset: row.get(8)?,
        screen_w: row.get(9)?,
        screen_h: row.get(10)?,
        density: row.get(11)?,
        with_gms: row.get::<_, i32>(12)? != 0,
        identity_json: row.get(13)?,
        play_protect_json: row.get(14)?,
        image_version: row.get(15)?,
        notes: row.get(16)?,
        tags,
        pinned: row.get::<_, i32>(18)? != 0,
        serial: row.get(19)?,
        created_at: row.get(20)?,
        updated_at: row.get(21)?,
        last_open_at: row.get(22)?,
        backed_up_at: row.get(23)?,
        deleted_at: row.get(24)?,
        apk_package: row.get(25)?,
    })
}

fn scan_apk(row: &Row<'_>) -> rusqlite::Result<MobileAPK> {
    let abis_raw: String = row.get(6)?;
    let abis: Vec<String> = serde_json::from_str(&abis_raw).unwrap_or_default();
    Ok(MobileAPK {
        package: row.get(0)?,
        label: row.get(1)?,
        version_name: row.get(2)?,
        version_code: row.get(3)?,
        launch_activity: row.get(4)?,
        orientation: row.get(5)?,
        abis,
        file_path: row.get(7)?,
        icon_data: row.get(8)?,
        device_id: row.get(9)?,
        proxy_id: row.get(10)?,
        notes: row.get(11)?,
        identity_json: row.get(12)?,
        android_id: row.get(13)?,
        shortcut_path: row.get(14)?,
        installed_at: row.get(15)?,
        last_open_at: row.get(16)?,
        deleted_at: row.get(17)?,
    })
}

fn profile_where(f: &ProfileFilter) -> (String, Vec<rusqlite::types::Value>) {
    let mut clauses = vec![if f.trashed {
        "deleted_at IS NOT NULL".to_string()
    } else {
        "deleted_at IS NULL".to_string()
    }];
    let mut args: Vec<rusqlite::types::Value> = Vec::new();
    let q = f.query.trim();
    if !q.is_empty() {
        if let Some(rest) = q.strip_prefix('#')
            && let Ok(n) = rest.parse::<i64>()
        {
            clauses.push("serial = ?".to_string());
            args.push(rusqlite::types::Value::Integer(n));
        } else {
            let like = format!("%{}%", like_escape(&fold_search(q)));
            clauses.push(
                "(anyprofile_fold(name) LIKE ? ESCAPE '\\' OR EXISTS (SELECT 1 FROM accounts a WHERE a.profile_id = profiles.id AND anyprofile_fold(a.login) LIKE ? ESCAPE '\\') OR anyprofile_fold(notes) LIKE ? ESCAPE '\\' OR anyprofile_fold(tags) LIKE ? ESCAPE '\\')".to_string(),
            );
            for _ in 0..4 {
                args.push(rusqlite::types::Value::Text(like.clone()));
            }
        }
    }
    if !f.tag.is_empty() {
        clauses.push("EXISTS (SELECT 1 FROM json_each(profiles.tags) WHERE value = ?)".to_string());
        args.push(rusqlite::types::Value::Text(f.tag.clone()));
    }
    if f.unfiled {
        clauses.push("folder_id IS NULL".to_string());
    } else if !f.folder_id.is_empty() {
        clauses.push("folder_id = ?".to_string());
        args.push(rusqlite::types::Value::Text(f.folder_id.clone()));
    }
    (clauses.join(" AND "), args)
}

fn accounts_by_ids(conn: &Connection, ids: &[String]) -> Result<HashMap<String, Vec<Account>>> {
    let mut out: HashMap<String, Vec<Account>> = HashMap::new();
    for chunk in ids.chunks(ID_CHUNK) {
        let marks = vec!["?"; chunk.len()].join(",");
        let sql = format!(
            "SELECT profile_id, {ACCOUNT_COLS} FROM accounts WHERE profile_id IN ({marks}) ORDER BY rowid"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(chunk.iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                Account {
                    site: r.get(1)?,
                    login: r.get(2)?,
                    has_password: r.get::<_, i32>(3)? != 0,
                    has_totp: r.get::<_, i32>(4)? != 0,
                    secret_key: r.get(5)?,
                },
            ))
        })?;
        for row in rows {
            let (pid, acc) = row?;
            out.entry(pid).or_default().push(acc);
        }
    }
    Ok(out)
}

fn extensions_by_ids(conn: &Connection, ids: &[String]) -> Result<HashMap<String, Vec<String>>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for chunk in ids.chunks(ID_CHUNK) {
        let marks = vec!["?"; chunk.len()].join(",");
        let sql = format!(
            "SELECT profile_id, extension_id FROM profile_extensions WHERE profile_id IN ({marks}) ORDER BY rowid"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(chunk.iter()), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (pid, eid) = row?;
            out.entry(pid).or_default().push(eid);
        }
    }
    Ok(out)
}

impl Store {
    // --- Profiles ---

    pub fn create_profile(&self, p: &mut Profile) -> Result<()> {
        if p.id.is_empty()
            || p.name.is_empty()
            || p.engine.is_empty()
            || p.persona_id.is_empty()
            || p.seed_hex.is_empty()
        {
            return Err(StorageError::InvalidInput(
                "profile needs id, name, engine, persona and seed".into(),
            ));
        }
        p.sites = normal_sites(&p.sites);
        let ts = now_rfc3339();
        p.created_at = ts.clone();
        p.updated_at = ts;
        let meta_json = serde_json::to_string(&p.engine_meta)?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO profiles (id, name, engine, engine_version, persona_id, seed_hex,
                platform, proxy_id, timezone, languages, ui_locale, lat, lon, site, sites,
                start_url, notes, tags, cdp_next_launch, pinned, created_at, updated_at,
                engine_meta, folder_id, serial)
             VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,(SELECT COALESCE(MAX(serial), 0) + 1 FROM profiles))",
            params![
                p.id,
                p.name,
                p.engine,
                p.engine_version,
                p.persona_id,
                p.seed_hex,
                p.platform,
                null_str(&p.proxy_id),
                p.timezone,
                p.languages,
                p.ui_locale,
                p.lat,
                p.lon,
                p.sites[0],
                tags_json(&p.sites),
                p.start_url,
                p.notes,
                tags_json(&p.tags),
                p.cdp_next_launch as i32,
                p.pinned as i32,
                p.created_at,
                p.updated_at,
                meta_json,
                null_str(&p.folder_id),
            ],
        )?;
        p.serial = conn.query_row(
            "SELECT serial FROM profiles WHERE id = ?",
            params![p.id],
            |r| r.get(0),
        )?;
        Ok(())
    }

    pub fn profile_count(&self) -> Result<i64> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.query_row("SELECT COUNT(*) FROM profiles", [], |r| r.get(0))?)
    }

    pub fn get_profile(&self, id: &str) -> Result<Profile> {
        let conn = self.conn.lock().unwrap();
        let sql = format!("SELECT {PROFILE_COLS} FROM profiles WHERE id = ?");
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(params![id])?;
        let Some(row) = rows.next()? else {
            return Err(StorageError::NotFound);
        };
        let mut p = scan_profile(row)?;
        drop(rows);
        drop(stmt);
        let ids = vec![p.id.clone()];
        let mut accs = accounts_by_ids(&conn, &ids)?;
        let mut exts = extensions_by_ids(&conn, &ids)?;
        p.accounts = accs.remove(&p.id).unwrap_or_default();
        p.extensions = exts.remove(&p.id).unwrap_or_default();
        Ok(p)
    }

    pub fn update_profile(&self, p: &Profile) -> Result<()> {
        let cur = self.get_profile(&p.id)?;
        if p.engine != cur.engine
            || p.persona_id != cur.persona_id
            || p.seed_hex != cur.seed_hex
            || p.platform != cur.platform
        {
            return Err(StorageError::InvalidInput(
                "engine, persona, seed and platform cannot change after creation".into(),
            ));
        }
        let sites = normal_sites(&p.sites);
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE profiles SET name=?, proxy_id=?, timezone=?, languages=?, ui_locale=?,
             lat=?, lon=?, site=?, sites=?, start_url=?, notes=?, tags=?, cdp_next_launch=?,
             pinned=?, updated_at=? WHERE id=?",
            params![
                p.name,
                null_str(&p.proxy_id),
                p.timezone,
                p.languages,
                p.ui_locale,
                p.lat,
                p.lon,
                sites[0],
                tags_json(&sites),
                p.start_url,
                p.notes,
                tags_json(&p.tags),
                p.cdp_next_launch as i32,
                p.pinned as i32,
                now_rfc3339(),
                p.id,
            ],
        )?;
        Ok(())
    }

    pub fn set_engine_version(&self, id: &str, version: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE profiles SET engine_version = ?, updated_at = ? WHERE id = ?",
            params![version, now_rfc3339(), id],
        )?;
        affected(n)
    }

    pub fn fingerprint_baseline(&self, id: &str) -> Result<String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT fp_baseline FROM profiles WHERE id = ?",
            params![id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(StorageError::NotFound)
    }

    pub fn save_fingerprint(
        &self,
        id: &str,
        baseline: &str,
        last: &str,
        verdict: &str,
        diff: &[String],
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE profiles SET
                fp_baseline = CASE WHEN ? = '' THEN fp_baseline ELSE ? END,
                fp_last = CASE WHEN ? = '' THEN fp_last ELSE ? END,
                fp_verdict = ?, fp_diff = ?, fp_checked_at = ? WHERE id = ?",
            params![
                baseline,
                baseline,
                last,
                last,
                verdict,
                tags_json(diff),
                now_rfc3339(),
                id,
            ],
        )?;
        Ok(())
    }

    pub fn reset_fingerprint(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE profiles SET fp_baseline = '', fp_last = '', fp_verdict = '',
             fp_diff = '[]', fp_checked_at = '' WHERE id = ?",
            params![id],
        )?;
        affected(n)
    }

    pub fn count_profiles(&self, f: &ProfileFilter) -> Result<i64> {
        let (where_sql, args) = profile_where(f);
        let conn = self.conn.lock().unwrap();
        let sql = format!("SELECT COUNT(*) FROM profiles WHERE {where_sql}");
        Ok(conn.query_row(&sql, params_from_iter(args.iter()), |r| r.get(0))?)
    }

    pub fn list_profiles(&self, f: &ProfileFilter) -> Result<Vec<Profile>> {
        let (where_sql, mut args) = profile_where(f);
        let mut sql = format!(
            "SELECT {PROFILE_COLS} FROM profiles WHERE {where_sql} ORDER BY pinned DESC, sort_order, created_at, id"
        );
        if f.limit > 0 {
            sql.push_str(" LIMIT ? OFFSET ?");
            args.push(rusqlite::types::Value::Integer(f.limit as i64));
            args.push(rusqlite::types::Value::Integer(f.offset.max(0) as i64));
        }
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(params_from_iter(args.iter()))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(scan_profile(row)?);
        }
        drop(rows);
        drop(stmt);
        if out.is_empty() {
            return Ok(out);
        }
        let ids: Vec<String> = out.iter().map(|p| p.id.clone()).collect();
        let mut accs = accounts_by_ids(&conn, &ids)?;
        let mut exts = extensions_by_ids(&conn, &ids)?;
        for p in &mut out {
            p.accounts = accs.remove(&p.id).unwrap_or_default();
            p.extensions = exts.remove(&p.id).unwrap_or_default();
        }
        Ok(out)
    }

    pub fn soft_delete_profile(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE profiles SET deleted_at = ?, updated_at = ? WHERE id = ?",
            params![now_rfc3339(), now_rfc3339(), id],
        )?;
        affected(n)
    }

    pub fn restore_profile(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE profiles SET deleted_at = NULL, updated_at = ? WHERE id = ?",
            params![now_rfc3339(), id],
        )?;
        affected(n)
    }

    pub fn purge_profile(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute("DELETE FROM profiles WHERE id = ?", params![id])?;
        affected(n)
    }

    pub fn mark_profile_opened(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE profiles SET last_open_at = ? WHERE id = ?",
            params![now_rfc3339(), id],
        )?;
        affected(n)
    }

    // --- Proxies ---

    pub fn create_proxy(&self, p: &mut Proxy) -> Result<()> {
        if p.id.is_empty() || p.host.is_empty() || p.port <= 0 {
            return Err(StorageError::InvalidInput(
                "proxy needs id, host and port".into(),
            ));
        }
        p.created_at = now_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO proxies (id, label, scheme, host, port, username, created_at, note, expires_on)
             VALUES (?,?,?,?,?,?,?,?,?)",
            params![
                p.id,
                p.label,
                p.scheme,
                p.host,
                p.port,
                p.username,
                p.created_at,
                p.note,
                p.expires_on,
            ],
        )?;
        Ok(())
    }

    pub fn get_proxy(&self, id: &str) -> Result<Proxy> {
        let conn = self.conn.lock().unwrap();
        let sql = format!("SELECT {PROXY_COLS} FROM proxies WHERE id = ?");
        conn.query_row(&sql, params![id], scan_proxy)
            .optional()?
            .ok_or(StorageError::NotFound)
    }

    pub fn list_proxies(&self) -> Result<Vec<Proxy>> {
        let conn = self.conn.lock().unwrap();
        let sql = format!("SELECT {PROXY_COLS} FROM proxies ORDER BY created_at, label");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], scan_proxy)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn update_proxy_meta(
        &self,
        id: &str,
        label: &str,
        note: &str,
        expires_on: &str,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE proxies SET label = ?, note = ?, expires_on = ? WHERE id = ?",
            params![label, note, expires_on, id],
        )?;
        affected(n)
    }

    pub fn update_proxy_connection(&self, p: &Proxy, reset_check: bool) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = if reset_check {
            conn.execute(
                "UPDATE proxies SET label=?, scheme=?, host=?, port=?, username=?, note=?, expires_on=?,
                 exit_ip='', country='', timezone='', lat=NULL, lon=NULL, rotating=0, exit_ip6='',
                 timezone6='', checked_at='', failed_at='' WHERE id=?",
                params![p.label, p.scheme, p.host, p.port, p.username, p.note, p.expires_on, p.id],
            )?
        } else {
            conn.execute(
                "UPDATE proxies SET label=?, scheme=?, host=?, port=?, username=?, note=?, expires_on=? WHERE id=?",
                params![p.label, p.scheme, p.host, p.port, p.username, p.note, p.expires_on, p.id],
            )?
        };
        affected(n)
    }

    pub fn save_proxy_check(&self, p: &Proxy) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE proxies SET exit_ip=?, country=?, timezone=?, lat=?, lon=?, rotating=?,
             exit_ip6=?, timezone6=?, checked_at=?, failed_at='' WHERE id=?",
            params![
                p.exit_ip,
                p.country,
                p.timezone,
                p.lat,
                p.lon,
                p.rotating as i32,
                p.exit_ip6,
                p.timezone6,
                now_rfc3339(),
                p.id,
            ],
        )?;
        affected(n)
    }

    pub fn save_proxy_failure(&self, id: &str) -> Result<()> {
        let ts = now_rfc3339();
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE proxies SET checked_at=?, failed_at=? WHERE id=?",
            params![ts, ts, id],
        )?;
        affected(n)
    }

    pub fn delete_proxy(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute("DELETE FROM proxies WHERE id = ?", params![id])?;
        affected(n)
    }

    pub fn proxy_usage(&self) -> Result<HashMap<String, Vec<String>>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT proxy_id, name FROM profiles WHERE proxy_id IS NOT NULL AND deleted_at IS NULL
             UNION ALL
             SELECT proxy_id, name FROM mobile_devices WHERE proxy_id IS NOT NULL AND deleted_at IS NULL
             ORDER BY name",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        for row in rows {
            let (id, name) = row?;
            out.entry(id).or_default().push(name);
        }
        Ok(out)
    }

    // --- Folders ---

    pub fn list_folders(&self) -> Result<Vec<Folder>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, color, sort_order, created_at FROM folders ORDER BY sort_order, created_at, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Folder {
                id: r.get(0)?,
                name: r.get(1)?,
                color: r.get(2)?,
                sort_order: r.get(3)?,
                created_at: r.get(4)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_folder(&self, id: &str) -> Result<Folder> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT id, name, color, sort_order, created_at FROM folders WHERE id = ?",
            params![id],
            |r| {
                Ok(Folder {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    color: r.get(2)?,
                    sort_order: r.get(3)?,
                    created_at: r.get(4)?,
                })
            },
        )
        .optional()?
        .ok_or(StorageError::NotFound)
    }

    pub fn create_folder(&self, f: &mut Folder) -> Result<()> {
        f.name = f.name.trim().to_string();
        if f.id.is_empty() || f.name.is_empty() {
            return Err(StorageError::InvalidInput(
                "folder needs id and name".into(),
            ));
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        if folder_name_taken(&tx, &f.name, "")? {
            return Err(StorageError::FolderNameTaken);
        }
        f.created_at = now_rfc3339();
        tx.execute(
            "INSERT INTO folders (id, name, color, sort_order, created_at) VALUES (?, ?, ?, ?, ?)",
            params![f.id, f.name, f.color, f.sort_order, f.created_at],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn rename_folder(&self, id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(StorageError::InvalidInput(
                "folder name must not be empty".into(),
            ));
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        if folder_name_taken(&tx, name, id)? {
            return Err(StorageError::FolderNameTaken);
        }
        let n = tx.execute("UPDATE folders SET name = ? WHERE id = ?", params![name, id])?;
        affected(n)?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_folder_color(&self, id: &str, color: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute("UPDATE folders SET color = ? WHERE id = ?", params![color, id])?;
        affected(n)
    }

    pub fn reorder_folders(&self, ids: &[String]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let existing: Vec<String> = {
            let mut stmt = tx.prepare("SELECT id FROM folders ORDER BY sort_order, created_at, id")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut known: HashSet<String> = existing.iter().cloned().collect();
        let mut order = Vec::with_capacity(existing.len());
        for id in ids {
            if !known.remove(id) {
                return Err(StorageError::InvalidInput(
                    "folder order contains an unknown or repeated id".into(),
                ));
            }
            order.push(id.clone());
        }
        for id in existing {
            if known.contains(&id) {
                order.push(id);
            }
        }
        for (i, id) in order.iter().enumerate() {
            tx.execute(
                "UPDATE folders SET sort_order = ? WHERE id = ?",
                params![i as i32, id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_folder(&self, id: &str, move_to: &str) -> Result<()> {
        if move_to == id {
            return Err(StorageError::InvalidInput(
                "cannot move profiles into the folder being deleted".into(),
            ));
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        if !move_to.is_empty() {
            let n: i64 = tx.query_row(
                "SELECT COUNT(*) FROM folders WHERE id = ?",
                params![move_to],
                |r| r.get(0),
            )?;
            if n == 0 {
                return Err(StorageError::NotFound);
            }
        }
        tx.execute(
            "UPDATE profiles SET folder_id = ? WHERE folder_id = ?",
            params![null_str(move_to), id],
        )?;
        let n = tx.execute("DELETE FROM folders WHERE id = ?", params![id])?;
        affected(n)?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_profile_folder(&self, profile_id: &str, folder_id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE profiles SET folder_id = ?, updated_at = ? WHERE id = ?",
            params![null_str(folder_id), now_rfc3339(), profile_id],
        )?;
        affected(n)
    }

    pub fn set_profiles_folder(&self, ids: &[String], folder_id: &str) -> Result<usize> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        if !folder_id.is_empty() {
            let exists: Option<String> = tx
                .query_row(
                    "SELECT id FROM folders WHERE id = ?",
                    params![folder_id],
                    |r| r.get(0),
                )
                .optional()?;
            if exists.is_none() {
                return Err(StorageError::NotFound);
            }
        }
        let mut seen = HashSet::new();
        for id in ids {
            if !seen.insert(id.clone()) {
                continue;
            }
            let n = tx.execute(
                "UPDATE profiles SET folder_id = ?, updated_at = ? WHERE id = ?",
                params![null_str(folder_id), now_rfc3339(), id],
            )?;
            affected(n)?;
        }
        tx.commit()?;
        Ok(seen.len())
    }

    pub fn folder_counts(&self) -> Result<HashMap<String, i32>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT COALESCE(folder_id, ''), COUNT(*) FROM profiles WHERE deleted_at IS NULL GROUP BY folder_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i32>(1)?)))?;
        let mut out = HashMap::new();
        for row in rows {
            let (id, n) = row?;
            out.insert(id, n);
        }
        Ok(out)
    }

    // --- Sessions ---

    pub fn start_session(&self, x: &mut Session) -> Result<()> {
        x.started_at = now_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO sessions (profile_id, engine, engine_version, proxy_id, started_at)
             VALUES (?, ?, ?, ?, ?)",
            params![x.profile_id, x.engine, x.engine_version, x.proxy_id, x.started_at],
        )?;
        x.id = conn.last_insert_rowid();
        conn.execute(
            "DELETE FROM sessions WHERE profile_id = ? AND id NOT IN
             (SELECT id FROM sessions WHERE profile_id = ? ORDER BY id DESC LIMIT ?)",
            params![x.profile_id, x.profile_id, MAX_SESSIONS],
        )?;
        Ok(())
    }

    pub fn end_session(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE sessions SET stopped_at = ? WHERE id = ? AND stopped_at = ''",
            params![now_rfc3339(), id],
        )?;
        Ok(())
    }

    pub fn set_session_exit(&self, id: i64, x: &Session) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE sessions SET exit_ip = ?, exit_country = ?, exit_tz = ?, exit_error = ?,
             exit_ip6 = ?, exit_tz6 = ? WHERE id = ?",
            params![
                x.exit_ip,
                x.exit_country,
                x.exit_tz,
                x.exit_error,
                x.exit_ip6,
                x.exit_tz6,
                id,
            ],
        )?;
        Ok(())
    }

    pub fn set_session_checks(&self, id: i64, checks: &Value) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE sessions SET checks = ? WHERE id = ?",
            params![serde_json::to_string(checks)?, id],
        )?;
        Ok(())
    }

    pub fn open_session(&self, profile_id: &str) -> Result<Option<Session>> {
        let conn = self.conn.lock().unwrap();
        let sql = format!(
            "SELECT {SESSION_COLS} FROM sessions WHERE profile_id = ? AND stopped_at = '' ORDER BY id DESC LIMIT 1"
        );
        Ok(conn.query_row(&sql, params![profile_id], scan_session).optional()?)
    }

    pub fn sessions(&self, profile_id: &str, limit: i32) -> Result<Vec<Session>> {
        let conn = self.conn.lock().unwrap();
        let sql = format!(
            "SELECT {SESSION_COLS} FROM sessions WHERE profile_id = ? ORDER BY id DESC LIMIT ?"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![profile_id, limit], scan_session)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn latest_exits(&self, profile_ids: &[String]) -> Result<HashMap<String, [Session; 2]>> {
        let mut out: HashMap<String, [Session; 2]> = HashMap::new();
        if profile_ids.is_empty() {
            return Ok(out);
        }
        let marks = vec!["?"; profile_ids.len()].join(",");
        let sql = format!(
            "SELECT {SESSION_COLS}, rn FROM (
                SELECT *, ROW_NUMBER() OVER (PARTITION BY profile_id ORDER BY id DESC) AS rn FROM sessions
                WHERE (exit_ip <> '' OR exit_error <> '') AND profile_id IN ({marks})
             ) WHERE rn <= 2"
        );
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(profile_ids.iter()), |r| {
            let s = scan_session(r)?;
            let rn: usize = r.get(14)?;
            Ok((s, rn))
        })?;
        for row in rows {
            let (s, rn) = row?;
            let pair = out.entry(s.profile_id.clone()).or_default();
            if (1..=2).contains(&rn) {
                pair[rn - 1] = s;
            }
        }
        Ok(out)
    }

    pub fn close_stale_sessions(&self, running: &HashSet<String>) -> Result<()> {
        let stale: Vec<i64> = {
            let conn = self.conn.lock().unwrap();
            let mut stmt = conn.prepare("SELECT id, profile_id FROM sessions WHERE stopped_at = ''")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            let mut v = Vec::new();
            for row in rows {
                let (id, pid) = row?;
                if !running.contains(&pid) {
                    v.push(id);
                }
            }
            v
        };
        for id in stale {
            self.end_session(id)?;
        }
        Ok(())
    }

    pub fn latest_checks(&self, profile_ids: &[String]) -> Result<HashMap<String, Value>> {
        let mut out = HashMap::new();
        if profile_ids.is_empty() {
            return Ok(out);
        }
        let marks = vec!["?"; profile_ids.len()].join(",");
        let sql = format!(
            "SELECT profile_id, checks FROM (
                SELECT profile_id, checks, ROW_NUMBER() OVER (PARTITION BY profile_id ORDER BY id DESC) AS rn FROM sessions
                WHERE checks <> '[]' AND profile_id IN ({marks})
             ) WHERE rn = 1"
        );
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(profile_ids.iter()), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (id, raw) = row?;
            out.insert(id, serde_json::from_str(&raw).unwrap_or(Value::Array(Vec::new())));
        }
        Ok(out)
    }

    // --- Snapshots ---

    pub fn add_snapshot(&self, x: &mut Snapshot) -> Result<()> {
        if x.created_at.is_empty() {
            x.created_at = now_rfc3339();
        }
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO snapshots (profile_id, created_at, reason, bytes, file) VALUES (?, ?, ?, ?, ?)",
            params![x.profile_id, x.created_at, x.reason, x.bytes, x.file],
        )?;
        x.id = conn.last_insert_rowid();
        Ok(())
    }

    pub fn snapshots(&self, profile_id: &str) -> Result<Vec<Snapshot>> {
        let conn = self.conn.lock().unwrap();
        let sql = format!("SELECT {SNAPSHOT_COLS} FROM snapshots WHERE profile_id = ? ORDER BY id DESC");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![profile_id], scan_snapshot)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_snapshot(&self, id: i64) -> Result<Snapshot> {
        let conn = self.conn.lock().unwrap();
        let sql = format!("SELECT {SNAPSHOT_COLS} FROM snapshots WHERE id = ?");
        conn.query_row(&sql, params![id], scan_snapshot)
            .optional()?
            .ok_or(StorageError::NotFound)
    }

    pub fn delete_snapshot(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute("DELETE FROM snapshots WHERE id = ?", params![id])?;
        affected(n)
    }

    pub fn snapshots_to_prune(
        &self,
        profile_id: &str,
        reason: &str,
        keep: i32,
    ) -> Result<Vec<Snapshot>> {
        let conn = self.conn.lock().unwrap();
        let sql = format!(
            "SELECT {SNAPSHOT_COLS} FROM snapshots WHERE profile_id = ? AND reason = ? ORDER BY id DESC LIMIT -1 OFFSET ?"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![profile_id, reason, keep], scan_snapshot)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn all_snapshots(&self) -> Result<Vec<Snapshot>> {
        let conn = self.conn.lock().unwrap();
        let sql = format!("SELECT {SNAPSHOT_COLS} FROM snapshots ORDER BY id");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], scan_snapshot)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn snapshot_bytes(&self) -> Result<i64> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.query_row("SELECT COALESCE(SUM(bytes), 0) FROM snapshots", [], |r| r.get(0))?)
    }

    // --- Templates ---

    pub fn list_templates(&self) -> Result<Vec<Template>> {
        let conn = self.conn.lock().unwrap();
        let sql = format!("SELECT {TEMPLATE_COLS} FROM templates ORDER BY name");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], scan_template)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_template(&self, id: &str) -> Result<Template> {
        let conn = self.conn.lock().unwrap();
        let sql = format!("SELECT {TEMPLATE_COLS} FROM templates WHERE id = ?");
        conn.query_row(&sql, params![id], scan_template)
            .optional()?
            .ok_or(StorageError::NotFound)
    }

    pub fn create_template(&self, t: &mut Template) -> Result<()> {
        t.name = t.name.trim().to_string();
        if t.id.is_empty() || t.name.is_empty() {
            return Err(StorageError::InvalidInput(
                "template needs id and name".into(),
            ));
        }
        let ts = now_rfc3339();
        t.created_at = ts.clone();
        t.updated_at = ts;
        let conn = self.conn.lock().unwrap();
        let sql = format!("INSERT INTO templates ({TEMPLATE_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)");
        conn.execute(
            &sql,
            params![
                t.id,
                t.name,
                t.site,
                tags_json(&t.sites),
                t.proxy_note,
                t.languages,
                t.ui_locale,
                t.engine,
                t.start_url,
                t.notes,
                tags_json(&t.tags),
                t.folder_id,
                t.created_at,
                t.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn update_template(&self, t: &mut Template) -> Result<()> {
        t.name = t.name.trim().to_string();
        if t.name.is_empty() {
            return Err(StorageError::InvalidInput(
                "template name must not be empty".into(),
            ));
        }
        t.updated_at = now_rfc3339();
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE templates SET name=?, site=?, sites=?, proxy_note=?, languages=?,
             ui_locale=?, engine=?, start_url=?, notes=?, tags=?, folder_id=?, updated_at=? WHERE id=?",
            params![
                t.name,
                t.site,
                tags_json(&t.sites),
                t.proxy_note,
                t.languages,
                t.ui_locale,
                t.engine,
                t.start_url,
                t.notes,
                tags_json(&t.tags),
                t.folder_id,
                t.updated_at,
                t.id,
            ],
        )?;
        affected(n)
    }

    pub fn delete_template(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute("DELETE FROM templates WHERE id = ?", params![id])?;
        affected(n)
    }

    // --- Accounts ---

    pub fn account(&self, profile_id: &str, site: &str) -> Result<Account> {
        let conn = self.conn.lock().unwrap();
        let sql = format!("SELECT {ACCOUNT_COLS} FROM accounts WHERE profile_id = ? AND site = ?");
        let found = conn
            .query_row(&sql, params![profile_id, site], |r| {
                Ok(Account {
                    site: r.get(0)?,
                    login: r.get(1)?,
                    has_password: r.get::<_, i32>(2)? != 0,
                    has_totp: r.get::<_, i32>(3)? != 0,
                    secret_key: r.get(4)?,
                })
            })
            .optional()?;
        Ok(found.unwrap_or_else(|| Account {
            site: site.to_string(),
            secret_key: format!("{profile_id}/{site}"),
            ..Default::default()
        }))
    }

    pub fn save_account(&self, profile_id: &str, a: &Account) -> Result<()> {
        if a.site.is_empty() || a.secret_key.is_empty() {
            return Err(StorageError::InvalidInput(
                "account needs a site and a secret key".into(),
            ));
        }
        if a.login.is_empty() && !a.has_password && !a.has_totp {
            return self.delete_account(profile_id, &a.site);
        }
        let conn = self.conn.lock().unwrap();
        conn.execute(
            &format!(
                "INSERT INTO accounts (profile_id, {ACCOUNT_COLS}) VALUES (?,?,?,?,?,?)
                 ON CONFLICT (profile_id, site) DO UPDATE SET login = excluded.login,
                 has_password = excluded.has_password, has_totp = excluded.has_totp"
            ),
            params![
                profile_id,
                a.site,
                a.login,
                a.has_password as i32,
                a.has_totp as i32,
                a.secret_key,
            ],
        )?;
        conn.execute(
            "UPDATE profiles SET updated_at = ? WHERE id = ?",
            params![now_rfc3339(), profile_id],
        )?;
        Ok(())
    }

    pub fn delete_account(&self, profile_id: &str, site: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM accounts WHERE profile_id = ? AND site = ?",
            params![profile_id, site],
        )?;
        Ok(())
    }

    // --- Custom Sites ---

    pub fn list_custom_sites(&self) -> Result<Vec<CustomSite>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, domains, start_url, color, created_at FROM custom_sites ORDER BY name",
        )?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let id: String = r.get(0)?;
            let domains_raw: String = r.get(2)?;
            let domains: Vec<String> = serde_json::from_str(&domains_raw)
                .map_err(|e| StorageError::Other(format!("custom site {id} domains: {e}")))?;
            out.push(CustomSite {
                id,
                name: r.get(1)?,
                domains,
                start_url: r.get(3)?,
                color: r.get(4)?,
                created_at: r.get(5)?,
            });
        }
        Ok(out)
    }

    pub fn create_custom_site(&self, c: &mut CustomSite) -> Result<()> {
        c.created_at = now_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO custom_sites (id, name, domains, start_url, color, created_at) VALUES (?,?,?,?,?,?)",
            params![c.id, c.name, tags_json(&c.domains), c.start_url, c.color, c.created_at],
        )?;
        Ok(())
    }

    pub fn update_custom_site(&self, c: &CustomSite) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE custom_sites SET name=?, domains=?, start_url=?, color=? WHERE id=?",
            params![c.name, tags_json(&c.domains), c.start_url, c.color, c.id],
        )?;
        affected(n)
    }

    pub fn delete_custom_site(&self, id: &str) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let changes: Vec<(String, String, String)> = {
            let mut stmt = tx.prepare(
                "SELECT id, sites FROM profiles WHERE EXISTS (SELECT 1 FROM json_each(sites) WHERE value = ?)",
            )?;
            let mut rows = stmt.query(params![id])?;
            let mut v = Vec::new();
            while let Some(r) = rows.next()? {
                let pid: String = r.get(0)?;
                let raw: String = r.get(1)?;
                let mut ids: Vec<String> = serde_json::from_str(&raw)
                    .map_err(|e| StorageError::Other(format!("profile {pid} sites: {e}")))?;
                ids.retain(|x| x != id);
                let left = normal_sites(&ids);
                v.push((pid, tags_json(&left), left[0].clone()));
            }
            v
        };
        for (pid, sites_json, first) in changes {
            tx.execute(
                "UPDATE profiles SET site = ?, sites = ?, updated_at = ? WHERE id = ?",
                params![first, sites_json, now_rfc3339(), pid],
            )?;
        }
        let n = tx.execute("DELETE FROM custom_sites WHERE id = ?", params![id])?;
        affected(n)?;
        tx.commit()?;
        Ok(())
    }

    // --- Extensions ---

    pub fn create_extension(&self, e: &mut Extension) -> Result<()> {
        e.created_at = now_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO extensions (id, name, version, created_at) VALUES (?,?,?,?)",
            params![e.id, e.name, e.version, e.created_at],
        )?;
        Ok(())
    }

    pub fn list_extensions(&self) -> Result<Vec<Extension>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT e.id, e.name, e.version, e.created_at,
                (SELECT COUNT(*) FROM profile_extensions pe JOIN profiles p ON p.id = pe.profile_id
                 WHERE pe.extension_id = e.id AND p.deleted_at IS NULL)
             FROM extensions e ORDER BY e.name COLLATE NOCASE, e.created_at",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Extension {
                id: r.get(0)?,
                name: r.get(1)?,
                version: r.get(2)?,
                created_at: r.get(3)?,
                profiles: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn delete_extension(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute("DELETE FROM extensions WHERE id = ?", params![id])?;
        affected(n)
    }

    pub fn set_profile_extension(&self, profile_id: &str, ext_id: &str, on: bool) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        if on {
            conn.execute(
                "INSERT OR IGNORE INTO profile_extensions (profile_id, extension_id) VALUES (?, ?)",
                params![profile_id, ext_id],
            )?;
        } else {
            conn.execute(
                "DELETE FROM profile_extensions WHERE profile_id = ? AND extension_id = ?",
                params![profile_id, ext_id],
            )?;
        }
        Ok(())
    }

    // --- Launches ---

    pub fn put_launch(&self, l: &Launch) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO launches (profile_id, pid, pid_start_time, relay_port, cdp_port, started_at)
             VALUES (?,?,?,?,?,?)
             ON CONFLICT(profile_id) DO UPDATE SET pid=excluded.pid,
             pid_start_time=excluded.pid_start_time, relay_port=excluded.relay_port,
             cdp_port=excluded.cdp_port, started_at=excluded.started_at",
            params![
                l.profile_id,
                l.pid,
                l.pid_start_time,
                l.relay_port,
                l.cdp_port,
                now_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn delete_launch(&self, profile_id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM launches WHERE profile_id = ?", params![profile_id])?;
        Ok(())
    }

    pub fn list_launches(&self) -> Result<Vec<Launch>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT profile_id, pid, pid_start_time, relay_port, cdp_port, started_at FROM launches",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Launch {
                profile_id: r.get(0)?,
                pid: r.get(1)?,
                pid_start_time: r.get(2)?,
                relay_port: r.get(3)?,
                cdp_port: r.get(4)?,
                started_at: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    // --- Mobile Devices ---

    pub fn create_mobile_device(&self, d: &mut MobileDevice) -> Result<()> {
        if d.id.is_empty() || d.name.is_empty() || d.driver.is_empty() || d.platform.is_empty() {
            return Err(StorageError::InvalidInput(
                "mobile device needs id, name, driver and platform".into(),
            ));
        }
        if d.preset.is_empty() {
            d.preset = "balanced".to_string();
        }
        if d.screen_w == 0 {
            d.screen_w = 780;
        }
        if d.screen_h == 0 {
            d.screen_h = 1688;
        }
        if d.density == 0 {
            d.density = 320;
        }
        let ts = now_rfc3339();
        d.created_at = ts.clone();
        d.updated_at = ts;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO mobile_devices (id, name, driver, platform, driver_ref, proxy_id, ram_mb,
                cpus, preset, screen_w, screen_h, density, with_gms, identity_json, image_version,
                notes, tags, pinned, created_at, updated_at, apk_package, serial)
             VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,(SELECT COALESCE(MAX(serial), 0) + 1 FROM mobile_devices))",
            params![
                d.id,
                d.name,
                d.driver,
                d.platform,
                d.driver_ref,
                null_str(&d.proxy_id),
                d.ram_mb,
                d.cpus,
                d.preset,
                d.screen_w,
                d.screen_h,
                d.density,
                d.with_gms as i32,
                d.identity_json,
                d.image_version,
                d.notes,
                tags_json(&d.tags),
                d.pinned as i32,
                d.created_at,
                d.updated_at,
                null_str(&d.apk_package),
            ],
        )?;
        d.serial = conn.query_row(
            "SELECT serial FROM mobile_devices WHERE id = ?",
            params![d.id],
            |r| r.get(0),
        )?;
        Ok(())
    }

    pub fn get_mobile_device(&self, id: &str) -> Result<MobileDevice> {
        let conn = self.conn.lock().unwrap();
        let sql = format!("SELECT {MOBILE_COLS} FROM mobile_devices WHERE id = ?");
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(params![id])?;
        let Some(row) = rows.next()? else {
            return Err(StorageError::NotFound);
        };
        scan_mobile(row)
    }

    pub fn update_mobile_device(&self, d: &MobileDevice) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE mobile_devices SET name=?, proxy_id=?, ram_mb=?, cpus=?, preset=?,
             screen_w=?, screen_h=?, density=?, with_gms=?, identity_json=?, notes=?, tags=?,
             pinned=?, updated_at=? WHERE id=?",
            params![
                d.name,
                null_str(&d.proxy_id),
                d.ram_mb,
                d.cpus,
                d.preset,
                d.screen_w,
                d.screen_h,
                d.density,
                d.with_gms as i32,
                d.identity_json,
                d.notes,
                tags_json(&d.tags),
                d.pinned as i32,
                now_rfc3339(),
                d.id,
            ],
        )?;
        affected(n)
    }

    pub fn set_mobile_driver_state(
        &self,
        id: &str,
        driver_ref: &str,
        image_version: &str,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE mobile_devices SET driver_ref=?, image_version=?, updated_at=? WHERE id=?",
            params![driver_ref, image_version, now_rfc3339(), id],
        )?;
        affected(n)
    }

    pub fn set_mobile_driver(&self, id: &str, driver: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE mobile_devices SET driver=?, updated_at=? WHERE id=?",
            params![driver, now_rfc3339(), id],
        )?;
        affected(n)
    }

    pub fn set_mobile_play_protect(&self, id: &str, raw_json: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE mobile_devices SET play_protect_json=? WHERE id=?",
            params![raw_json, id],
        )?;
        affected(n)
    }

    pub fn list_mobile_devices(&self, f: &ProfileFilter) -> Result<Vec<MobileDevice>> {
        let mut clauses = vec![if f.trashed {
            "deleted_at IS NOT NULL".to_string()
        } else {
            "deleted_at IS NULL".to_string()
        }];
        let mut args: Vec<rusqlite::types::Value> = Vec::new();
        let q = f.query.trim();
        if !q.is_empty() {
            if let Some(rest) = q.strip_prefix('#')
                && let Ok(n) = rest.parse::<i64>()
            {
                clauses.push("serial = ?".to_string());
                args.push(rusqlite::types::Value::Integer(n));
            } else {
                let like = format!("%{}%", like_escape(q));
                clauses.push(
                    "(name LIKE ? ESCAPE '\\' OR notes LIKE ? ESCAPE '\\' OR tags LIKE ? ESCAPE '\\')"
                        .to_string(),
                );
                for _ in 0..3 {
                    args.push(rusqlite::types::Value::Text(like.clone()));
                }
            }
        }
        if !f.tag.is_empty() {
            clauses.push(
                "EXISTS (SELECT 1 FROM json_each(mobile_devices.tags) WHERE value = ?)".to_string(),
            );
            args.push(rusqlite::types::Value::Text(f.tag.clone()));
        }
        let sql = format!(
            "SELECT {MOBILE_COLS} FROM mobile_devices WHERE {} ORDER BY pinned DESC, sort_order, created_at",
            clauses.join(" AND ")
        );
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(params_from_iter(args.iter()))?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            out.push(scan_mobile(r)?);
        }
        Ok(out)
    }

    pub fn trash_mobile_device(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE mobile_devices SET deleted_at = ?, updated_at = ? WHERE id = ?",
            params![now_rfc3339(), now_rfc3339(), id],
        )?;
        affected(n)
    }

    pub fn restore_mobile_device(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE mobile_devices SET deleted_at = NULL, updated_at = ? WHERE id = ?",
            params![now_rfc3339(), id],
        )?;
        affected(n)
    }

    pub fn purge_mobile_device(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute("DELETE FROM mobile_devices WHERE id = ?", params![id])?;
        affected(n)
    }

    pub fn mark_mobile_opened(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE mobile_devices SET last_open_at = ? WHERE id = ?",
            params![now_rfc3339(), id],
        )?;
        affected(n)
    }

    pub fn mark_mobile_backed_up(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE mobile_devices SET backed_up_at = ? WHERE id = ?",
            params![now_rfc3339(), id],
        )?;
        affected(n)
    }

    pub fn put_mobile_launch(&self, l: &MobileLaunch) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO mobile_launches (device_id, pid, pid_start_time, adb_port, relay_port, started_at)
             VALUES (?,?,?,?,?,?)
             ON CONFLICT(device_id) DO UPDATE SET pid=excluded.pid,
             pid_start_time=excluded.pid_start_time, adb_port=excluded.adb_port,
             relay_port=excluded.relay_port, started_at=excluded.started_at",
            params![
                l.device_id,
                l.pid,
                l.pid_start_time,
                l.adb_port,
                l.relay_port,
                now_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn delete_mobile_launch(&self, device_id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM mobile_launches WHERE device_id = ?",
            params![device_id],
        )?;
        Ok(())
    }

    pub fn list_mobile_launches(&self) -> Result<Vec<MobileLaunch>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT device_id, pid, pid_start_time, adb_port, relay_port, started_at FROM mobile_launches",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(MobileLaunch {
                device_id: r.get(0)?,
                pid: r.get(1)?,
                pid_start_time: r.get(2)?,
                adb_port: r.get(3)?,
                relay_port: r.get(4)?,
                started_at: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    // --- Mobile APKs ---

    pub fn list_mobile_apks(&self) -> Result<Vec<MobileAPK>> {
        let conn = self.conn.lock().unwrap();
        let sql = format!(
            "SELECT {APK_COLS} FROM mobile_apks WHERE deleted_at = '' ORDER BY last_open_at DESC, label ASC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], scan_apk)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn list_trashed_mobile_apks(&self) -> Result<Vec<MobileAPK>> {
        let conn = self.conn.lock().unwrap();
        let sql = format!(
            "SELECT {APK_COLS} FROM mobile_apks WHERE deleted_at != '' ORDER BY deleted_at DESC, label ASC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], scan_apk)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_mobile_apk(&self, pkg: &str) -> Result<MobileAPK> {
        let conn = self.conn.lock().unwrap();
        let sql = format!("SELECT {APK_COLS} FROM mobile_apks WHERE package = ?");
        conn.query_row(&sql, params![pkg], scan_apk)
            .optional()?
            .ok_or(StorageError::NotFound)
    }

    pub fn checkpoint_wal(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    pub fn upsert_mobile_apk(&self, a: &mut MobileAPK) -> Result<()> {
        if a.package.is_empty() || a.label.is_empty() {
            return Err(StorageError::InvalidInput(
                "mobile apk needs package and label".into(),
            ));
        }
        if a.orientation.is_empty() {
            a.orientation = "auto".to_string();
        }
        if a.version_name.is_empty() {
            a.version_name = "1.0".to_string();
        }
        if a.installed_at.is_empty() {
            a.installed_at = now_rfc3339();
        }
        let conn = self.conn.lock().unwrap();
        let sql = format!(
            "INSERT INTO mobile_apks ({APK_COLS})
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, '')
             ON CONFLICT(package) DO UPDATE SET
                label = excluded.label,
                version_name = excluded.version_name,
                version_code = excluded.version_code,
                launch_activity = excluded.launch_activity,
                orientation = excluded.orientation,
                abis_json = excluded.abis_json,
                file_path = CASE WHEN excluded.file_path != '' THEN excluded.file_path ELSE mobile_apks.file_path END,
                icon_data = CASE WHEN excluded.icon_data != '' THEN excluded.icon_data ELSE mobile_apks.icon_data END,
                device_id = excluded.device_id,
                proxy_id = excluded.proxy_id,
                notes = excluded.notes,
                identity_json = CASE WHEN excluded.identity_json != '' THEN excluded.identity_json ELSE mobile_apks.identity_json END,
                android_id = CASE WHEN excluded.android_id != '' THEN excluded.android_id ELSE mobile_apks.android_id END,
                shortcut_path = CASE WHEN excluded.shortcut_path != '' THEN excluded.shortcut_path ELSE mobile_apks.shortcut_path END,
                deleted_at = ''"
        );
        conn.execute(
            &sql,
            params![
                a.package,
                a.label,
                a.version_name,
                a.version_code,
                a.launch_activity,
                a.orientation,
                tags_json(&a.abis),
                a.file_path,
                a.icon_data,
                a.device_id,
                a.proxy_id,
                a.notes,
                a.identity_json,
                a.android_id,
                a.shortcut_path,
                a.installed_at,
                a.last_open_at,
            ],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_mobile_apk(
        &self,
        pkg: &str,
        label: &str,
        orientation: &str,
        proxy_id: &str,
        notes: &str,
        identity_json: &str,
        android_id: &str,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE mobile_apks SET label = ?, orientation = ?, proxy_id = ?, notes = ?, identity_json = ?, android_id = ? WHERE package = ?",
            params![label, orientation, proxy_id, notes, identity_json, android_id, pkg],
        )?;
        affected(n)
    }

    pub fn set_mobile_apk_identity(
        &self,
        pkg: &str,
        identity_json: &str,
        android_id: &str,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE mobile_apks SET identity_json = ?, android_id = ? WHERE package = ?",
            params![identity_json, android_id, pkg],
        )?;
        affected(n)
    }

    pub fn set_mobile_apk_orientation(&self, pkg: &str, orientation: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE mobile_apks SET orientation = ? WHERE package = ?",
            params![orientation, pkg],
        )?;
        affected(n)
    }

    pub fn set_mobile_apk_device(&self, pkg: &str, device_id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE mobile_apks SET device_id = ? WHERE package = ?",
            params![device_id, pkg],
        )?;
        affected(n)
    }

    pub fn set_mobile_apk_shortcut(&self, pkg: &str, path: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE mobile_apks SET shortcut_path = ? WHERE package = ?",
            params![path, pkg],
        )?;
        affected(n)
    }

    pub fn touch_mobile_apk_opened(&self, pkg: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE mobile_apks SET last_open_at = ? WHERE package = ?",
            params![now_rfc3339(), pkg],
        )?;
        Ok(())
    }

    pub fn trash_mobile_apk(&self, pkg: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE mobile_apks SET deleted_at = ? WHERE package = ?",
            params![now_rfc3339(), pkg],
        )?;
        affected(n)
    }

    pub fn restore_mobile_apk(&self, pkg: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE mobile_apks SET deleted_at = '' WHERE package = ?",
            params![pkg],
        )?;
        affected(n)
    }

    pub fn delete_mobile_apk(&self, pkg: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM mobile_apks WHERE package = ?", params![pkg])?;
        Ok(())
    }
}

fn folder_name_taken(tx: &Connection, name: &str, except_id: &str) -> Result<bool> {
    let want = name.trim();
    let mut stmt = tx.prepare("SELECT id, name FROM folders")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (id, other) = row?;
        if id != except_id && other.trim().eq_ignore_ascii_case(want) {
            return Ok(true);
        }
    }
    Ok(false)
}
