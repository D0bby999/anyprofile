// SPDX-License-Identifier: AGPL-3.0-or-later

use data_encoding::BASE32_NOPAD;
use hmac::{Hmac, Mac};
use sha1::Sha1;
use url::Url;

use crate::error::{Result, StorageError};

pub const PERIOD: u64 = 30;

type HmacSha1 = Hmac<Sha1>;

pub fn parse_secret(raw: &str) -> Result<Vec<u8>> {
    let mut s = raw.trim().to_string();
    if s.len() >= 10 && s[..10].eq_ignore_ascii_case("otpauth://") {
        let u = Url::parse(&s)
            .map_err(|_| StorageError::InvalidInput("not a valid authenticator secret".into()))?;
        if !u.host_str().unwrap_or_default().eq_ignore_ascii_case("totp") {
            return Err(StorageError::InvalidInput(
                "not a valid authenticator secret".into(),
            ));
        }
        let mut secret = String::new();
        for (k, v) in u.query_pairs() {
            match k.as_ref() {
                "algorithm" if !v.is_empty() && !v.eq_ignore_ascii_case("SHA1") => {
                    return Err(StorageError::InvalidInput(
                        "not a valid authenticator secret: only SHA1 codes are supported".into(),
                    ));
                }
                "digits" if !v.is_empty() && v != "6" => {
                    return Err(StorageError::InvalidInput(
                        "not a valid authenticator secret: only 6-digit codes are supported".into(),
                    ));
                }
                "period" if !v.is_empty() && v != "30" => {
                    return Err(StorageError::InvalidInput(
                        "not a valid authenticator secret: only 30-second codes are supported"
                            .into(),
                    ));
                }
                "secret" => secret = v.into_owned(),
                _ => {}
            }
        }
        s = secret;
    }

    let cleaned: String = s
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '='))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let key = BASE32_NOPAD
        .decode(cleaned.as_bytes())
        .map_err(|_| StorageError::InvalidInput("not a valid authenticator secret".into()))?;
    if key.len() < 10 {
        return Err(StorageError::InvalidInput(
            "not a valid authenticator secret".into(),
        ));
    }
    Ok(key)
}

pub fn code(key: &[u8], unix_secs: i64) -> (String, i32) {
    let counter = (unix_secs as u64) / PERIOD;
    let msg = counter.to_be_bytes();
    let mut mac = HmacSha1::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(&msg);
    let h = mac.finalize().into_bytes();
    let off = (h[h.len() - 1] & 0x0f) as usize;
    let bin = u32::from_be_bytes([h[off], h[off + 1], h[off + 2], h[off + 3]]) & 0x7fff_ffff;
    let rem = PERIOD as i32 - (unix_secs.rem_euclid(PERIOD as i64)) as i32;
    (format!("{:06}", bin % 1_000_000), rem)
}
