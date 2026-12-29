// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use zip::ZipArchive;

const MAX_BYTES: u64 = 100 << 20;
const MAX_FILES: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
}

pub fn unpack(src: &Path, dst: &Path) -> Result<Manifest, String> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::create_dir(dst).map_err(|e| e.to_string())?;
    let res = (|| -> Result<Manifest, String> {
        let meta = fs::metadata(src).map_err(|e| e.to_string())?;
        if meta.is_dir() {
            let mut total = 0u64;
            let mut files = 0usize;
            copy_dir(src, dst, &mut total, &mut files)?;
        } else {
            extract_file(src, dst)?;
        }
        if !dst.join("manifest.json").exists() {
            hoist_single_dir(dst)?;
        }
        read_manifest(dst)
    })();
    if res.is_err() {
        let _ = fs::remove_dir_all(dst);
    }
    res
}

pub fn read_manifest(dir: &Path) -> Result<Manifest, String> {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        manifest_version: i32,
        #[serde(default)]
        name: String,
        #[serde(default)]
        version: String,
        #[serde(default)]
        default_locale: String,
    }
    let bytes = fs::read(dir.join("manifest.json")).map_err(|_| "no valid manifest.json".to_string())?;
    let clean = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let raw: Raw = serde_json::from_slice(clean).map_err(|_| "no valid manifest.json".to_string())?;
    if raw.name.is_empty()
        || raw.version.is_empty()
        || (raw.manifest_version != 2 && raw.manifest_version != 3)
    {
        return Err("no valid manifest.json".into());
    }
    let mut name = raw.name;
    if let Some(rest) = name.strip_prefix("__MSG_")
        && !raw.default_locale.is_empty()
    {
        let key = rest.trim_end_matches("__").to_ascii_lowercase();
        let locale_dir = Path::new(&raw.default_locale)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let msg_path = dir.join("_locales").join(locale_dir).join("messages.json");
        if let Ok(mb) = fs::read(msg_path) {
            #[derive(Deserialize)]
            struct Msg {
                #[serde(default)]
                message: String,
            }
            let mc = mb.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&mb);
            if let Ok(msgs) = serde_json::from_slice::<HashMap<String, Msg>>(mc) {
                for (k, v) in msgs {
                    if k.to_ascii_lowercase() == key && !v.message.is_empty() {
                        name = v.message;
                        break;
                    }
                }
            }
        }
    }
    Ok(Manifest {
        name,
        version: raw.version,
    })
}

fn extract_file(src: &Path, dst: &Path) -> Result<(), String> {
    let raw = fs::read(src).map_err(|e| e.to_string())?;
    let payload = if raw.starts_with(b"Cr24") {
        strip_crx(&raw)?
    } else {
        &raw[..]
    };
    let mut zr = ZipArchive::new(Cursor::new(payload))
        .map_err(|e| format!("not a zip or crx file: {e}"))?;
    if zr.len() > MAX_FILES {
        return Err(format!("more than {MAX_FILES} files"));
    }
    let mut total = 0u64;
    for i in 0..zr.len() {
        let mut entry = zr.by_index(i).map_err(|e| e.to_string())?;
        let norm = entry.name().replace('\\', "/");
        let rel = safe_rel_path(&norm).ok_or_else(|| format!("unsafe path {:?} in the archive", entry.name()))?;
        let target = dst.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let left = MAX_BYTES.saturating_sub(total);
        let mut buf = Vec::new();
        let n = entry
            .by_ref()
            .take(left + 1)
            .read_to_end(&mut buf)
            .map_err(|e| e.to_string())? as u64;
        if n > left {
            return Err(format!("the extension is larger than {} MB", MAX_BYTES >> 20));
        }
        fs::write(&target, &buf).map_err(|e| e.to_string())?;
        total += n;
    }
    Ok(())
}

fn safe_rel_path(s: &str) -> Option<PathBuf> {
    if s.is_empty() || s.contains(':') {
        return None;
    }
    let mut out = PathBuf::new();
    for c in Path::new(s).components() {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return None,
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn strip_crx(b: &[u8]) -> Result<&[u8], String> {
    if b.len() < 16 {
        return Err("truncated crx file".into());
    }
    let ver = u32::from_le_bytes(b[4..8].try_into().unwrap());
    let skip: usize = match ver {
        2 => {
            let pk = u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize;
            let sig = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
            16usize.saturating_add(pk).saturating_add(sig)
        }
        3 => {
            let hdr = u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize;
            12usize.saturating_add(hdr)
        }
        _ => return Err("unknown crx version".into()),
    };
    if skip > b.len() {
        return Err("truncated crx file".into());
    }
    Ok(&b[skip..])
}

fn copy_dir(src: &Path, dst: &Path, total: &mut u64, files: &mut usize) -> Result<(), String> {
    for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let ft = entry.file_type().map_err(|e| e.to_string())?;
        let target = dst.join(entry.file_name());
        if ft.is_dir() {
            fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            copy_dir(&entry.path(), &target, total, files)?;
        } else if ft.is_file() {
            *files += 1;
            if *files > MAX_FILES {
                return Err(format!("more than {MAX_FILES} files"));
            }
            let data = fs::read(entry.path()).map_err(|e| e.to_string())?;
            *total = total.saturating_add(data.len() as u64);
            if *total > MAX_BYTES {
                return Err(format!("the extension is larger than {} MB", MAX_BYTES >> 20));
            }
            fs::write(&target, data).map_err(|e| e.to_string())?;
        } else {
            return Err(format!("{} is not a regular file", entry.path().display()));
        }
    }
    Ok(())
}

fn hoist_single_dir(dst: &Path) -> Result<(), String> {
    let entries: Vec<_> = fs::read_dir(dst)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok())
        .collect();
    if entries.len() != 1 || !entries[0].file_type().map(|t| t.is_dir()).unwrap_or(false) {
        return Err("no valid manifest.json".into());
    }
    let inner = entries[0].path();
    for kid in fs::read_dir(&inner).map_err(|e| e.to_string())? {
        let kid = kid.map_err(|e| e.to_string())?;
        fs::rename(kid.path(), dst.join(kid.file_name())).map_err(|e| e.to_string())?;
    }
    fs::remove_dir(&inner).map_err(|e| e.to_string())
}
