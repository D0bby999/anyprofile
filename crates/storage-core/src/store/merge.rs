// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::{HashMap, HashSet};
use std::path::Path;

use rusqlite::{Connection, Transaction, params};

use crate::error::{Result, StorageError};
use crate::store::models::{Folder, MergeResult, MergedAccount};
use crate::store::{Store, null_str};

impl Store {
    pub fn merge<F>(&self, backup_db: impl AsRef<Path>, before_commit: Option<F>) -> Result<MergeResult>
    where
        F: FnOnce(&MergeResult) -> Result<()>,
    {
        let mut conn = self.conn.lock().unwrap();
        let path_str = backup_db.as_ref().to_string_lossy().into_owned();
        conn.execute("ATTACH DATABASE ? AS bak", params![path_str])?;

        let outcome = merge_attached(&mut conn, before_commit);
        let _ = conn.execute("DETACH DATABASE bak", []);
        outcome
    }

    pub fn account_keys(&self) -> Result<Vec<MergedAccount>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT secret_key, has_password, has_totp FROM accounts")?;
        let rows = stmt.query_map([], |r| {
            Ok(MergedAccount {
                secret_key: r.get(0)?,
                password: r.get::<_, i32>(1)? != 0,
                totp: r.get::<_, i32>(2)? != 0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

fn merge_attached<F>(conn: &mut Connection, before_commit: Option<F>) -> Result<MergeResult>
where
    F: FnOnce(&MergeResult) -> Result<()>,
{
    let mine: i32 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM main.schema_version",
        [],
        |r| r.get(0),
    )?;
    let theirs: i32 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM bak.schema_version",
        [],
        |r| r.get(0),
    )?;
    if theirs > mine {
        return Err(StorageError::NewerDatabase);
    }
    if theirs < 22 {
        let legacy: i64 = conn.query_row(
            "SELECT (SELECT COUNT(*) FROM bak.profiles WHERE engine = 'apostate' OR persona_id IN ('apostate-macos', 'apostate-windows'))
                  + (SELECT COUNT(*) FROM bak.templates WHERE engine = 'apostate')",
            [],
            |r| r.get(0),
        )?;
        if legacy > 0 {
            return Err(StorageError::LegacyEngineMigrationBlocked);
        }
    }

    let tx = conn.transaction()?;
    let mut res = MergeResult::default();

    let (proxies, proxies_here) = new_ids(&tx, "proxies")?;
    res.proxies = proxies;
    res.proxies_here = proxies_here;
    let (sites, _) = new_ids(&tx, "custom_sites")?;
    res.sites = sites;
    let (extensions, _) = new_ids(&tx, "extensions")?;
    res.extensions = extensions;

    for t in ["proxies", "custom_sites", "extensions"] {
        let cols = shared_cols(&tx, t, &[])?;
        tx.execute(
            &format!(
                "INSERT INTO main.{t} ({cols}) SELECT {cols} FROM bak.{t} WHERE id NOT IN (SELECT id FROM main.{t})"
            ),
            [],
        )?;
    }

    let org = merge_organization(&tx)?;
    let folder_ids = org.folder_ids;
    res.folders = org.folders;
    res.templates = org.templates;

    tx.execute(
        "INSERT OR IGNORE INTO main.settings (key, value)
         SELECT key, value FROM bak.settings
         WHERE key IN ('language','default_engine','default_site','default_proxy','on_open',
                       'max_concurrent_launches','profile_order','snapshots_auto','snapshots_keep',
                       'update_auto','mobile_fast_start','pro_install_id','pro_state','onboarded')",
        [],
    )?;

    res.profiles = query_strs(
        &tx,
        "SELECT id FROM bak.profiles WHERE id NOT IN (SELECT id FROM main.profiles) ORDER BY serial",
    )?;
    let all_profiles: i64 = tx.query_row("SELECT COUNT(*) FROM bak.profiles", [], |r| r.get(0))?;
    res.profiles_here = (all_profiles as usize).saturating_sub(res.profiles.len());

    let p_cols = shared_cols(&tx, "profiles", &["serial", "folder_id"])?;
    let acc_cols = shared_cols(&tx, "accounts", &[])?;
    for id in &res.profiles {
        let bak_folder: String = tx.query_row(
            "SELECT COALESCE(folder_id, '') FROM bak.profiles WHERE id = ?",
            params![id],
            |r| r.get(0),
        )?;
        let mapped = folder_ids.get(&bak_folder).map(String::as_str).unwrap_or("");
        tx.execute(
            &format!(
                "INSERT INTO main.profiles ({p_cols}, folder_id, serial)
                 SELECT {p_cols}, ?, (SELECT COALESCE(MAX(serial), 0) + 1 FROM main.profiles)
                 FROM bak.profiles WHERE id = ?"
            ),
            params![null_str(mapped), id],
        )?;
        tx.execute(
            &format!(
                "INSERT INTO main.accounts ({acc_cols}) SELECT {acc_cols} FROM bak.accounts WHERE profile_id = ?"
            ),
            params![id],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO main.profile_extensions (profile_id, extension_id)
             SELECT profile_id, extension_id FROM bak.profile_extensions
             WHERE profile_id = ? AND extension_id IN (SELECT id FROM main.extensions)",
            params![id],
        )?;
        let mut stmt = tx.prepare(
            "SELECT secret_key, has_password, has_totp FROM bak.accounts WHERE profile_id = ?",
        )?;
        let rows = stmt.query_map(params![id], |r| {
            Ok(MergedAccount {
                secret_key: r.get(0)?,
                password: r.get::<_, i32>(1)? != 0,
                totp: r.get::<_, i32>(2)? != 0,
            })
        })?;
        for r in rows {
            res.accounts.push(r?);
        }
    }

    if let Some(cb) = before_commit {
        cb(&res)?;
    }
    tx.commit()?;
    Ok(res)
}

struct OrgMerge {
    folder_ids: HashMap<String, String>,
    folders: Vec<String>,
    templates: Vec<String>,
}

fn merge_organization(tx: &Transaction<'_>) -> Result<OrgMerge> {
    let source = read_folders(tx, "bak")?;
    let mut existing = read_folders(tx, "main")?;
    let mut mapping = HashMap::new();
    mapping.insert(String::new(), String::new());
    let mut added_folders = Vec::new();
    let mut added_templates = Vec::new();

    for f in source {
        let target = existing
            .iter()
            .find(|l| l.id == f.id)
            .or_else(|| {
                existing
                    .iter()
                    .find(|l| l.name.trim().eq_ignore_ascii_case(f.name.trim()))
            })
            .map(|l| l.id.clone());

        let orig_id = f.id.clone();
        let resolved = match target {
            Some(id) => id,
            None => {
                tx.execute(
                    "INSERT INTO main.folders (id, name, color, sort_order, created_at) VALUES (?,?,?,?,?)",
                    params![f.id, f.name, f.color, f.sort_order, f.created_at],
                )?;
                let id = f.id.clone();
                added_folders.push(id.clone());
                existing.push(f);
                id
            }
        };
        mapping.insert(orig_id, resolved);
    }

    let pending: Vec<(String, String)> = {
        let mut stmt = tx.prepare(
            "SELECT id, folder_id FROM bak.templates WHERE id NOT IN (SELECT id FROM main.templates) ORDER BY rowid",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    if !pending.is_empty() {
        let cols = shared_cols(tx, "templates", &["folder_id"])?;
        for (tid, fid) in pending {
            let mapped = mapping.get(&fid).map(String::as_str).unwrap_or("");
            tx.execute(
                &format!(
                    "INSERT INTO main.templates ({cols}, folder_id) SELECT {cols}, ? FROM bak.templates WHERE id = ?"
                ),
                params![mapped, tid],
            )?;
            added_templates.push(tid);
        }
    }
    Ok(OrgMerge {
        folder_ids: mapping,
        folders: added_folders,
        templates: added_templates,
    })
}

fn read_folders(tx: &Transaction<'_>, schema: &str) -> Result<Vec<Folder>> {
    let mut stmt = tx.prepare(&format!(
        "SELECT id, name, color, sort_order, created_at FROM {schema}.folders ORDER BY sort_order, created_at, id"
    ))?;
    let rows = stmt.query_map([], |r| {
        Ok(Folder {
            id: r.get(0)?,
            name: r.get(1)?,
            color: r.get(2)?,
            sort_order: r.get(3)?,
            created_at: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn new_ids(tx: &Transaction<'_>, table: &str) -> Result<(Vec<String>, usize)> {
    let ids = query_strs(
        tx,
        &format!("SELECT id FROM bak.{table} WHERE id NOT IN (SELECT id FROM main.{table}) ORDER BY rowid"),
    )?;
    let all: i64 = tx.query_row(&format!("SELECT COUNT(*) FROM bak.{table}"), [], |r| r.get(0))?;
    Ok((ids.clone(), (all as usize).saturating_sub(ids.len())))
}

fn shared_cols(tx: &Transaction<'_>, table: &str, except: &[&str]) -> Result<String> {
    let mine = query_strs_1(tx, "SELECT name FROM pragma_table_info(?, 'main')", table)?;
    let theirs: HashSet<String> = query_strs_1(tx, "SELECT name FROM pragma_table_info(?, 'bak')", table)?
        .into_iter()
        .collect();
    let skip: HashSet<&str> = except.iter().copied().collect();
    let cols: Vec<String> = mine
        .into_iter()
        .filter(|c| theirs.contains(c) && !skip.contains(c.as_str()))
        .map(|c| format!("\"{c}\""))
        .collect();
    if cols.is_empty() {
        return Err(StorageError::Other(format!(
            "table {table} has no columns in common"
        )));
    }
    Ok(cols.join(","))
}

fn query_strs(tx: &Transaction<'_>, sql: &str) -> Result<Vec<String>> {
    let mut stmt = tx.prepare(sql)?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn query_strs_1(tx: &Transaction<'_>, sql: &str, arg: &str) -> Result<Vec<String>> {
    let mut stmt = tx.prepare(sql)?;
    let rows = stmt.query_map(params![arg], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}
