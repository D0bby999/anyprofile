// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use crate::error::{Result, StorageError};

pub const SERVICE_PROXY: &str = "dev.anyprofile.proxy";
pub const SERVICE_COOKIE_KEY: &str = "dev.anyprofile.cookie-key";
pub const SERVICE_ACCOUNT_PASSWORD: &str = "dev.anyprofile.account-password";
pub const SERVICE_TOTP: &str = "dev.anyprofile.totp";
pub const SERVICE_SNAPSHOT_KEY: &str = "dev.anyprofile.snapshot-key";
pub const SERVICE_API_TOKEN: &str = "dev.anyprofile.api-token";
pub const SERVICE_VAULT_KEY: &str = "dev.anyprofile.vault-key";

const VAULT_AAD: &[u8] = b"anyprofile-vault-v1";
const NONCE_LEN: usize = 12;

const LEGACY_SERVICES: &[&str] = &[
    SERVICE_API_TOKEN,
    SERVICE_SNAPSHOT_KEY,
    SERVICE_PROXY,
    SERVICE_COOKIE_KEY,
    SERVICE_ACCOUNT_PASSWORD,
    SERVICE_TOTP,
];

pub trait SecretStore: Send + Sync {
    fn get(&self, service: &str, account: &str) -> Result<Vec<u8>>;
    fn set(&self, service: &str, account: &str, data: &[u8]) -> Result<()>;
    fn delete(&self, service: &str, account: &str) -> Result<()>;
    fn accounts(&self, _service: &str) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
    fn supports_listing(&self) -> bool {
        false
    }
}

#[derive(Default)]
pub struct MemorySecretStore {
    inner: Mutex<BTreeMap<String, Vec<u8>>>,
}

impl MemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for MemorySecretStore {
    fn get(&self, service: &str, account: &str) -> Result<Vec<u8>> {
        let map = self.inner.lock().unwrap();
        map.get(&vault_key(service, account))
            .cloned()
            .ok_or(StorageError::SecretNotFound)
    }

    fn set(&self, service: &str, account: &str, data: &[u8]) -> Result<()> {
        let mut map = self.inner.lock().unwrap();
        map.insert(vault_key(service, account), data.to_vec());
        Ok(())
    }

    fn delete(&self, service: &str, account: &str) -> Result<()> {
        let mut map = self.inner.lock().unwrap();
        map.remove(&vault_key(service, account));
        Ok(())
    }

    fn accounts(&self, service: &str) -> Result<Vec<String>> {
        let map = self.inner.lock().unwrap();
        let mut out = Vec::new();
        for k in map.keys() {
            if let Some((svc, acct)) = k.split_once('\0')
                && svc == service
            {
                out.push(acct.to_string());
            }
        }
        Ok(out)
    }

    fn supports_listing(&self) -> bool {
        true
    }
}

#[derive(Serialize, Deserialize)]
struct VaultFile {
    // Go's encoding/json encodes map[string][]byte values as standard base64 strings.
    #[serde(default)]
    items: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    gone: Vec<String>,
}

struct VaultState {
    aead: Option<Aes256Gcm>,
    items: BTreeMap<String, Vec<u8>>,
    gone: BTreeSet<String>,
    loaded: bool,
}

impl Drop for VaultState {
    fn drop(&mut self) {
        for v in self.items.values_mut() {
            v.zeroize();
        }
    }
}

pub struct Vault<S: SecretStore> {
    store: S,
    path: PathBuf,
    state: Mutex<VaultState>,
}

impl<S: SecretStore> Vault<S> {
    pub fn new(path: impl Into<PathBuf>, store: S) -> Self {
        Self {
            store,
            path: path.into(),
            state: Mutex::new(VaultState {
                aead: None,
                items: BTreeMap::new(),
                gone: BTreeSet::new(),
                loaded: false,
            }),
        }
    }

    pub fn unlock(&self) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        self.unlock_locked(&mut st)
    }

    pub fn move_in(&self) -> Result<()> {
        if !self.store.supports_listing() {
            return Ok(());
        }
        let mut st = self.state.lock().unwrap();
        self.unlock_locked(&mut st)?;
        let mut errs = Vec::new();
        for &svc in LEGACY_SERVICES {
            let accts = self.store.accounts(svc)?;
            for acct in accts {
                let k = vault_key(svc, &acct);
                if !st.items.contains_key(&k) && !st.gone.contains(&k) {
                    match self.store.get(svc, &acct) {
                        Err(StorageError::SecretNotFound) => continue,
                        Err(e) => return Err(e),
                        Ok(secret) => {
                            st.items.insert(k.clone(), secret);
                            if let Err(e) = self.save_locked(&st) {
                                st.items.remove(&k);
                                return Err(e);
                            }
                        }
                    }
                }
                if let Err(e) = self.store.delete(svc, &acct) {
                    errs.push(format!("remove {svc}: {e}"));
                }
            }
        }
        if errs.is_empty() {
            Ok(())
        } else {
            Err(StorageError::Other(errs.join("; ")))
        }
    }

    fn unlock_locked(&self, st: &mut VaultState) -> Result<()> {
        if st.loaded {
            return Ok(());
        }
        let (exists, sealed) = match fs::read(&self.path) {
            Ok(bytes) => (true, bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (false, Vec::new()),
            Err(e) => return Err(e.into()),
        };

        let mut key = match self.store.get(SERVICE_VAULT_KEY, "app") {
            Ok(k) => k,
            Err(StorageError::SecretNotFound) if exists => return Err(StorageError::VaultKeyLost),
            Err(StorageError::SecretNotFound) => {
                let mut k = vec![0u8; 32];
                getrandom::getrandom(&mut k)
                    .map_err(|e| StorageError::Other(format!("getrandom: {e}")))?;
                self.store.set(SERVICE_VAULT_KEY, "app", &k)?;
                k
            }
            Err(e) => return Err(e),
        };

        if key.len() != 32 {
            let n = key.len();
            key.zeroize();
            return Err(StorageError::Other(format!(
                "vault key has {n} bytes, want 32"
            )));
        }
        let aead = Aes256Gcm::new_from_slice(&key)
            .map_err(|e| StorageError::Other(format!("aes-gcm init: {e}")))?;
        key.zeroize();

        let mut items = BTreeMap::new();
        let mut gone = BTreeSet::new();
        if exists {
            if sealed.len() < NONCE_LEN {
                return Err(StorageError::Other(format!(
                    "read {}: too short",
                    self.path.display()
                )));
            }
            let nonce = Nonce::from_slice(&sealed[..NONCE_LEN]);
            let mut plain = aead
                .decrypt(
                    nonce,
                    Payload {
                        msg: &sealed[NONCE_LEN..],
                        aad: VAULT_AAD,
                    },
                )
                .map_err(|_| {
                    StorageError::Other(format!(
                        "read {}: cipher: message authentication failed",
                        self.path.display()
                    ))
                })?;
            let parsed: std::result::Result<VaultFile, serde_json::Error> =
                serde_json::from_slice(&plain);
            plain.zeroize();
            let vf = parsed.map_err(|e| {
                StorageError::Other(format!("read {}: {e}", self.path.display()))
            })?;
            for (k, b64) in vf.items {
                let raw = BASE64.decode(b64.as_bytes()).map_err(|e| {
                    StorageError::Other(format!("read {}: invalid base64: {e}", self.path.display()))
                })?;
                items.insert(k, raw);
            }
            for k in vf.gone {
                gone.insert(k);
            }
        }

        st.aead = Some(aead);
        st.items = items;
        st.gone = gone;
        st.loaded = true;
        Ok(())
    }

    fn save_locked(&self, st: &VaultState) -> Result<()> {
        let aead = st
            .aead
            .as_ref()
            .ok_or_else(|| StorageError::Other("vault not unlocked".into()))?;
        let mut encoded_items = BTreeMap::new();
        for (k, v) in &st.items {
            encoded_items.insert(k.clone(), BASE64.encode(v));
        }
        let vf = VaultFile {
            items: encoded_items,
            gone: st.gone.iter().cloned().collect(),
        };
        let mut plain = serde_json::to_vec(&vf)?;
        let mut nonce_bytes = [0u8; NONCE_LEN];
        getrandom::getrandom(&mut nonce_bytes)
            .map_err(|e| StorageError::Other(format!("getrandom: {e}")))?;
        let ct = aead
            .encrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: &plain,
                    aad: VAULT_AAD,
                },
            )
            .map_err(|e| StorageError::Other(format!("aes-gcm encrypt: {e}")));
        plain.zeroize();
        let ct = ct?;

        let mut out = Vec::with_capacity(NONCE_LEN + ct.len());
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ct);

        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = tmp_vault_path(&self.path);
        {
            use std::io::Write;
            let mut f = fs::File::create(&tmp)?;
            chmod_private_file(&tmp)?;
            f.write_all(&out)?;
            f.sync_all()?;
        }
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

impl<S: SecretStore> SecretStore for Vault<S> {
    fn get(&self, service: &str, account: &str) -> Result<Vec<u8>> {
        let mut st = self.state.lock().unwrap();
        self.unlock_locked(&mut st)?;
        let k = vault_key(service, account);
        if let Some(v) = st.items.get(&k) {
            return Ok(v.clone());
        }
        if st.gone.contains(&k) {
            return Err(StorageError::SecretNotFound);
        }
        let s = self.store.get(service, account)?;
        st.items.insert(k.clone(), s.clone());
        if let Err(e) = self.save_locked(&st) {
            st.items.remove(&k);
            return Err(e);
        }
        Ok(s)
    }

    fn set(&self, service: &str, account: &str, data: &[u8]) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        self.unlock_locked(&mut st)?;
        let k = vault_key(service, account);
        let mut old = st.items.insert(k.clone(), data.to_vec());
        let was_gone = st.gone.remove(&k);
        if let Err(e) = self.save_locked(&st) {
            if let Some(prev) = old.take() {
                if let Some(mut failed) = st.items.insert(k.clone(), prev) {
                    failed.zeroize();
                }
            } else if let Some(mut failed) = st.items.remove(&k) {
                failed.zeroize();
            }
            if was_gone {
                st.gone.insert(k);
            }
            return Err(e);
        }
        if let Some(mut prev) = old {
            prev.zeroize();
        }
        Ok(())
    }

    fn delete(&self, service: &str, account: &str) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        self.unlock_locked(&mut st)?;
        let _ = self.store.delete(service, account);
        let k = vault_key(service, account);
        let mut old = st.items.remove(&k);
        let was_gone = !st.gone.insert(k.clone());
        if let Err(e) = self.save_locked(&st) {
            if let Some(prev) = old.take() {
                st.items.insert(k.clone(), prev);
            }
            if !was_gone {
                st.gone.remove(&k);
            }
            return Err(e);
        }
        if let Some(mut prev) = old {
            prev.zeroize();
        }
        Ok(())
    }
}

fn vault_key(service: &str, account: &str) -> String {
    format!("{service}\0{account}")
}

fn tmp_vault_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".tmp");
    PathBuf::from(os)
}

#[cfg(unix)]
pub(crate) fn chmod_private_file(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
pub(crate) fn chmod_private_file(_path: &Path) -> std::io::Result<()> {
    Ok(())
}
