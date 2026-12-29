// SPDX-License-Identifier: AGPL-3.0-or-later

//! Binary-compatible APSNAP1 chunked AES-256-GCM encrypted tar.gz snapshots.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;

const MAGIC: &[u8] = b"APSNAP1\n";
const CHUNK_SIZE: usize = 1 << 20;
pub const MAX_UNPACKED: u64 = 20 << 30;

fn chunk_nonce(base: &[u8; 12], idx: u64) -> [u8; 12] {
    let mut n = *base;
    let ctr = idx.to_be_bytes();
    for k in 0..8 {
        n[4 + k] ^= ctr[k];
    }
    n
}

fn chunk_aad(idx: u64, last: bool) -> [u8; 9] {
    let mut a = [0u8; 9];
    a[..8].copy_from_slice(&idx.to_be_bytes());
    if last {
        a[8] = 1;
    }
    a
}

struct Sealer<W: Write> {
    w: W,
    gcm: Aes256Gcm,
    base: [u8; 12],
    idx: u64,
    buf: Vec<u8>,
    written: u64,
}

impl<W: Write> Sealer<W> {
    fn new(mut w: W, key: &[u8]) -> Result<Self, String> {
        if key.len() != 32 {
            return Err("snapshot key must be 32 bytes".into());
        }
        let gcm = Aes256Gcm::new_from_slice(key).map_err(|e| e.to_string())?;
        let mut base = [0u8; 12];
        getrandom::getrandom(&mut base).map_err(|e| e.to_string())?;
        let mut head = Vec::with_capacity(MAGIC.len() + 4 + 12);
        head.extend_from_slice(MAGIC);
        head.extend_from_slice(&(CHUNK_SIZE as u32).to_be_bytes());
        head.extend_from_slice(&base);
        w.write_all(&head).map_err(|e| e.to_string())?;
        Ok(Self {
            w,
            gcm,
            base,
            idx: 0,
            buf: Vec::new(),
            written: head.len() as u64,
        })
    }

    fn emit(&mut self, plain: &[u8], last: bool) -> io::Result<()> {
        let nonce_bytes = chunk_nonce(&self.base, self.idx);
        let aad = chunk_aad(self.idx, last);
        let ct = self
            .gcm
            .encrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: plain,
                    aad: &aad,
                },
            )
            .map_err(|_| io::Error::other("aes-gcm seal failed"))?;
        self.idx += 1;
        let len_bytes = (ct.len() as u32).to_be_bytes();
        self.w.write_all(&len_bytes)?;
        self.w.write_all(&ct)?;
        self.written += 4 + ct.len() as u64;
        Ok(())
    }

    fn finish(mut self) -> io::Result<u64> {
        let tail = std::mem::take(&mut self.buf);
        self.emit(&tail, true)?;
        self.w.flush()?;
        Ok(self.written)
    }
}

impl<W: Write> Write for Sealer<W> {
    fn write(&mut self, p: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(p);
        while self.buf.len() > CHUNK_SIZE {
            let chunk: Vec<u8> = self.buf.drain(..CHUNK_SIZE).collect();
            self.emit(&chunk, false)?;
        }
        Ok(p.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.w.flush()
    }
}

struct Opener<R: Read> {
    r: R,
    gcm: Aes256Gcm,
    base: [u8; 12],
    max_ct: usize,
    idx: u64,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
}

impl<R: Read> Opener<R> {
    fn new(mut r: R, key: &[u8]) -> Result<Self, String> {
        if key.len() != 32 {
            return Err("snapshot key must be 32 bytes".into());
        }
        let gcm = Aes256Gcm::new_from_slice(key).map_err(|e| e.to_string())?;
        let mut head = [0u8; 8 + 4 + 12];
        r.read_exact(&mut head)
            .map_err(|_| "snapshot is damaged or was made with another key".to_string())?;
        if &head[..8] != MAGIC {
            return Err("snapshot is damaged or was made with another key".into());
        }
        let cs = u32::from_be_bytes(head[8..12].try_into().unwrap()) as usize;
        if cs == 0 || cs > (16 << 20) {
            return Err("snapshot is damaged or was made with another key".into());
        }
        let mut base = [0u8; 12];
        base.copy_from_slice(&head[12..24]);
        Ok(Self {
            r,
            gcm,
            base,
            max_ct: cs + 16,
            idx: 0,
            buf: Vec::new(),
            pos: 0,
            eof: false,
        })
    }

    fn next_chunk(&mut self) -> io::Result<()> {
        let mut len_b = [0u8; 4];
        self.r.read_exact(&mut len_b)?;
        let len = u32::from_be_bytes(len_b) as usize;
        if len < 16 || len > self.max_ct {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "snapshot is damaged or was made with another key",
            ));
        }
        let mut ct = vec![0u8; len];
        self.r.read_exact(&mut ct)?;
        let nonce_bytes = chunk_nonce(&self.base, self.idx);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let aad_mid = chunk_aad(self.idx, false);
        let aad_last = chunk_aad(self.idx, true);

        if let Ok(plain) = self.gcm.decrypt(
            nonce,
            Payload {
                msg: &ct,
                aad: &aad_mid,
            },
        ) {
            self.idx += 1;
            self.buf = plain;
            self.pos = 0;
            return Ok(());
        }
        if let Ok(plain) = self.gcm.decrypt(
            nonce,
            Payload {
                msg: &ct,
                aad: &aad_last,
            },
        ) {
            // Trailing data after the final chunk must fail decryption.
            let mut extra = [0u8; 1];
            if self.r.read(&mut extra)? != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "snapshot is damaged or was made with another key",
                ));
            }
            self.idx += 1;
            self.buf = plain;
            self.pos = 0;
            self.eof = true;
            return Ok(());
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "snapshot is damaged or was made with another key",
        ))
    }
}

impl<R: Read> Read for Opener<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.pos < self.buf.len() {
                let n = out.len().min(self.buf.len() - self.pos);
                out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
                self.pos += n;
                return Ok(n);
            }
            if self.eof {
                return Ok(0);
            }
            self.next_chunk()?;
        }
    }
}

pub fn write_dir<W: Write>(
    w: W,
    src_dir: &Path,
    key: &[u8],
    skip: &dyn Fn(&str, bool) -> bool,
) -> Result<u64, String> {
    let sealer = Sealer::new(w, key)?;
    let gz = GzEncoder::new(sealer, Compression::default());
    let mut tar = tar::Builder::new(gz);
    append_dir_filtered(&mut tar, src_dir, Path::new(""), skip)?;
    let gz = tar.into_inner().map_err(|e| e.to_string())?;
    let sealer = gz.finish().map_err(|e| e.to_string())?;
    sealer.finish().map_err(|e| e.to_string())
}

fn append_dir_filtered<W: Write>(
    tar: &mut tar::Builder<W>,
    root: &Path,
    rel: &Path,
    skip: &dyn Fn(&str, bool) -> bool,
) -> Result<(), String> {
    let cur = if rel.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel)
    };
    let Ok(entries) = fs::read_dir(&cur) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let child_rel = rel.join(entry.file_name());
        let rel_str = child_rel.to_string_lossy().replace('\\', "/");
        if skip(&rel_str, ft.is_dir()) {
            continue;
        }
        if ft.is_dir() {
            append_dir_filtered(tar, root, &child_rel, skip)?;
        } else if ft.is_file() {
            tar.append_path_with_name(entry.path(), &child_rel)
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub fn restore_dir<R: Read>(r: R, dst_dir: &Path, key: &[u8]) -> Result<u64, String> {
    let opener = Opener::new(r, key)?;
    let gz = GzDecoder::new(opener);
    let mut ar = tar::Archive::new(gz);
    let mut total = 0u64;
    for entry in ar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path().map_err(|e| e.to_string())?.into_owned();
        let rel = clean_rel(&path).ok_or_else(|| format!("unsafe path in snapshot: {:?}", path))?;
        let target = dst_dir.join(rel);
        if entry.header().entry_type().is_dir() {
            fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            continue;
        }
        if !entry.header().entry_type().is_file() {
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut f = fs::File::create(&target).map_err(|e| e.to_string())?;
        let n = io::copy(&mut entry, &mut f).map_err(|e| e.to_string())?;
        total = total.saturating_add(n);
        if total > MAX_UNPACKED {
            return Err("snapshot exceeds maximum unpacked size".into());
        }
    }
    Ok(total)
}

fn clean_rel(p: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(s) => out.push(s),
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

/// Multi-entry encrypted tar.gz archive compatible with Go `internal/snapshot.NewArchive`.
pub struct Archive<W: Write> {
    tar: tar::Builder<GzEncoder<Sealer<W>>>,
}

impl<W: Write> Archive<W> {
    pub fn new(w: W, key: &[u8]) -> Result<Self, String> {
        let sealer = Sealer::new(w, key)?;
        let gz = GzEncoder::new(sealer, Compression::default());
        Ok(Self {
            tar: tar::Builder::new(gz),
        })
    }

    pub fn add_file(&mut self, name: &str, data: &[u8]) -> Result<(), String> {
        let mut hdr = tar::Header::new_gnu();
        hdr.set_size(data.len() as u64);
        hdr.set_mode(0o600);
        hdr.set_cksum();
        self.tar
            .append_data(&mut hdr, name, data)
            .map_err(|e| e.to_string())
    }

    pub fn add_dir(
        &mut self,
        src_dir: &Path,
        prefix: &str,
        skip: &dyn Fn(&str, bool) -> bool,
    ) -> Result<(), String> {
        append_dir_prefixed(&mut self.tar, src_dir, Path::new(""), Path::new(prefix), skip)
    }

    pub fn finish(self) -> Result<u64, String> {
        let gz = self.tar.into_inner().map_err(|e| e.to_string())?;
        let sealer = gz.finish().map_err(|e| e.to_string())?;
        sealer.finish().map_err(|e| e.to_string())
    }
}

fn append_dir_prefixed<W: Write>(
    tar: &mut tar::Builder<W>,
    root: &Path,
    rel: &Path,
    prefix: &Path,
    skip: &dyn Fn(&str, bool) -> bool,
) -> Result<(), String> {
    let cur = if rel.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel)
    };
    let Ok(entries) = fs::read_dir(&cur) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let child_rel = rel.join(entry.file_name());
        let rel_str = child_rel.to_string_lossy().replace('\\', "/");
        if skip(&rel_str, ft.is_dir()) {
            continue;
        }
        if ft.is_dir() {
            append_dir_prefixed(tar, root, &child_rel, prefix, skip)?;
        } else if ft.is_file() {
            let tar_name = if prefix.as_os_str().is_empty() {
                child_rel
            } else {
                prefix.join(&child_rel)
            };
            tar.append_path_with_name(entry.path(), &tar_name)
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Decrypts an APSNAP1 stream into `dst_dir`, holding entries matching `keep` in memory instead of disk.
pub fn read_keeping<R: Read>(
    r: R,
    key: &[u8],
    dst_dir: &Path,
    keep: &dyn Fn(&str) -> bool,
) -> Result<std::collections::HashMap<String, Vec<u8>>, String> {
    let opener = Opener::new(r, key)?;
    let gz = GzDecoder::new(opener);
    let mut ar = tar::Archive::new(gz);
    let mut kept = std::collections::HashMap::new();
    let mut total = 0u64;
    for entry in ar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path().map_err(|e| e.to_string())?.into_owned();
        let rel = clean_rel(&path).ok_or_else(|| format!("unsafe path in backup: {:?}", path))?;
        let name = rel.to_string_lossy().replace('\\', "/");
        if entry.header().entry_type().is_dir() {
            fs::create_dir_all(dst_dir.join(&rel)).map_err(|e| e.to_string())?;
            continue;
        }
        if !entry.header().entry_type().is_file() {
            continue;
        }
        if keep(&name) {
            let mut buf = Vec::new();
            let n = io::copy(&mut entry, &mut buf).map_err(|e| e.to_string())?;
            total = total.saturating_add(n);
            kept.insert(name, buf);
        } else {
            let target = dst_dir.join(&rel);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut f = fs::File::create(&target).map_err(|e| e.to_string())?;
            let n = io::copy(&mut entry, &mut f).map_err(|e| e.to_string())?;
            total = total.saturating_add(n);
        }
        if total > MAX_UNPACKED {
            return Err("backup exceeds maximum unpacked size".into());
        }
    }
    Ok(kept)
}
