// SPDX-License-Identifier: AGPL-3.0-or-later

//! Streaming APK / XAPK / APKS / APKM inspector (AXML manifest + ABI detection).

use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use zip::ZipArchive;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectResult {
    pub file_path: String,
    pub size_bytes: u64,
    pub package: String,
    pub label: String,
    pub version_name: String,
    pub version_code: i32,
    pub min_sdk: i32,
    pub target_sdk: i32,
    pub launch_activity: String,
    pub orientation: String,
    pub abis: Vec<String>,
    pub is_split_bundle: bool,
    pub icon_data_url: String,
}

pub fn inspect_file(path: &Path) -> Result<InspectResult, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("stat {}: {e}", path.display()))?;
    let file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut zr = ZipArchive::new(file).map_err(|e| format!("not a valid apk/zip: {e}"))?;

    let mut abis = BTreeSet::new();
    let mut has_manifest = false;
    let mut manifest_bytes = Vec::new();
    let mut split_apks = Vec::new();

    for i in 0..zr.len() {
        let Ok(mut entry) = zr.by_index(i) else {
            continue;
        };
        let name = entry.name().to_string();
        if name == "AndroidManifest.xml" {
            has_manifest = true;
            let _ = entry.read_to_end(&mut manifest_bytes);
        } else if let Some(rest) = name.strip_prefix("lib/")
            && let Some((abi, _)) = rest.split_once('/')
            && !abi.is_empty()
        {
            abis.insert(abi.to_string());
        } else if name.ends_with(".apk") && !name.contains('/') {
            split_apks.push(name);
        }
    }

    let mut res = InspectResult {
        file_path: path.to_string_lossy().into_owned(),
        size_bytes: meta.len(),
        orientation: "auto".into(),
        abis: abis.into_iter().collect(),
        is_split_bundle: !has_manifest && !split_apks.is_empty(),
        ..Default::default()
    };

    // XAPK manifest.json fallback for split bundles
    if res.is_split_bundle
        && let Ok(mut entry) = zr.by_name("manifest.json")
    {
        let mut raw = Vec::new();
        if entry.read_to_end(&mut raw).is_ok()
            && let Ok(v) = serde_json::from_slice::<serde_json::Value>(&raw)
        {
            res.package = v
                .get("package_name")
                .and_then(|s| s.as_str())
                .unwrap_or_default()
                .to_string();
            res.label = v
                .get("name")
                .and_then(|s| s.as_str())
                .unwrap_or_default()
                .to_string();
            res.version_name = v
                .get("version_name")
                .and_then(|s| s.as_str())
                .unwrap_or_default()
                .to_string();
            res.version_code = v
                .get("version_code")
                .and_then(|n| n.as_i64().or_else(|| n.as_str().and_then(|s| s.parse().ok())))
                .unwrap_or(0) as i32;
        }
    }

    if !manifest_bytes.is_empty() {
        parse_axml_manifest(&manifest_bytes, &mut res);
    }
    if res.label.is_empty() {
        res.label = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Android App")
            .to_string();
    }
    Ok(res)
}

fn parse_axml_manifest(data: &[u8], out: &mut InspectResult) {
    // Minimal resilient Android Binary XML (AXML) string pool + manifest/activity extractor.
    if data.len() < 16 {
        return;
    }
    let u16le = |off: usize| -> u16 { u16::from_le_bytes([data[off], data[off + 1]]) };
    let u32le = |off: usize| -> u32 {
        u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
    };

    if u16le(0) != 0x0003 {
        return;
    }
    let mut strings: Vec<String> = Vec::new();
    let mut pos = u16le(2) as usize;

    while pos + 8 <= data.len() {
        let chunk_type = u16le(pos);
        let hdr_size = u16le(pos + 2) as usize;
        let chunk_size = u32le(pos + 4) as usize;
        if chunk_size < 8 || pos + chunk_size > data.len() {
            break;
        }
        match chunk_type {
            // RES_STRING_POOL_TYPE
            0x0001 if pos + 28 <= data.len() => {
                let count = u32le(pos + 8) as usize;
                let flags = u32le(pos + 16);
                let strings_start = u32le(pos + 20) as usize;
                let is_utf8 = (flags & (1 << 8)) != 0;
                for idx in 0..count {
                    let off_pos = pos + hdr_size + idx * 4;
                    if off_pos + 4 > pos + chunk_size {
                        break;
                    }
                    let s_off = pos + strings_start + u32le(off_pos) as usize;
                    let s = if is_utf8 {
                        decode_axml_utf8(data, s_off)
                    } else {
                        decode_axml_utf16(data, s_off)
                    };
                    strings.push(s.unwrap_or_default());
                }
            }
            // RES_XML_START_ELEMENT_TYPE
            0x0102 if pos + 36 <= data.len() => {
                let elem_name = strings
                    .get(u32le(pos + 20) as usize)
                    .map(String::as_str)
                    .unwrap_or_default();
                let attr_start = u16le(pos + 24) as usize;
                let attr_size = u16le(pos + 26) as usize;
                let attr_count = u16le(pos + 28) as usize;
                let base = pos + hdr_size + attr_start;

                for a in 0..attr_count {
                    let ap = base + a * attr_size;
                    if ap + 20 > pos + chunk_size {
                        break;
                    }
                    let aname = strings
                        .get(u32le(ap + 4) as usize)
                        .map(String::as_str)
                        .unwrap_or_default();
                    let raw_str_idx = u32le(ap + 8);
                    let val_type = data[ap + 15];
                    let val_data = u32le(ap + 16);
                    let str_val = if raw_str_idx != 0xffff_ffff {
                        strings.get(raw_str_idx as usize).cloned()
                    } else if val_type == 0x03 {
                        strings.get(val_data as usize).cloned()
                    } else {
                        None
                    };

                    if elem_name == "manifest" {
                        match aname {
                            "package" => {
                                if let Some(s) = str_val {
                                    out.package = s;
                                }
                            }
                            "versionName" => {
                                if let Some(s) = str_val {
                                    out.version_name = s;
                                }
                            }
                            "versionCode" => {
                                out.version_code = val_data as i32;
                            }
                            _ => {}
                        }
                    } else if elem_name == "uses-sdk" {
                        match aname {
                            "minSdkVersion" => out.min_sdk = val_data as i32,
                            "targetSdkVersion" => out.target_sdk = val_data as i32,
                            _ => {}
                        }
                    } else if elem_name == "application" && aname == "label" {
                        if let Some(s) = str_val
                            && !s.is_empty()
                        {
                            out.label = s;
                        }
                    } else if elem_name == "activity"
                        && aname == "name"
                        && out.launch_activity.is_empty()
                        && let Some(s) = str_val
                    {
                        out.launch_activity = s;
                    }
                }
            }
            _ => {}
        }
        pos += chunk_size;
    }
}

fn decode_axml_utf8(data: &[u8], mut off: usize) -> Option<String> {
    if off >= data.len() {
        return None;
    }
    if data[off] & 0x80 != 0 {
        off += 2;
    } else {
        off += 1;
    }
    if off >= data.len() {
        return None;
    }
    let byte_len = if data[off] & 0x80 != 0 {
        if off + 1 >= data.len() {
            return None;
        }
        let hi = (data[off] & 0x7f) as usize;
        let lo = data[off + 1] as usize;
        off += 2;
        (hi << 8) | lo
    } else {
        let len = data[off] as usize;
        off += 1;
        len
    };
    if off + byte_len > data.len() {
        return None;
    }
    Some(String::from_utf8_lossy(&data[off..off + byte_len]).into_owned())
}

fn decode_axml_utf16(data: &[u8], mut off: usize) -> Option<String> {
    if off + 2 > data.len() {
        return None;
    }
    let first = u16::from_le_bytes([data[off], data[off + 1]]) as usize;
    let char_len = if first & 0x8000 != 0 {
        if off + 4 > data.len() {
            return None;
        }
        let lo = u16::from_le_bytes([data[off + 2], data[off + 3]]) as usize;
        off += 4;
        ((first & 0x7fff) << 16) | lo
    } else {
        off += 2;
        first
    };
    if off + char_len * 2 > data.len() {
        return None;
    }
    let units: Vec<u16> = data[off..off + char_len * 2]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .collect();
    Some(String::from_utf16_lossy(&units))
}
