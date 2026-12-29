// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fmt;

pub const RETRY_SAFE: &str = "safe";
pub const RETRY_NEVER: &str = "never";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppError {
    pub code: String,
    pub msg: String,
    pub retry: String,
}

impl AppError {
    pub fn new(code: impl Into<String>, msg: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            msg: msg.into(),
            retry: String::new(),
        }
    }

    pub fn retryable(code: impl Into<String>, msg: impl Into<String>) -> Self {
        Self::new(code, msg).safe()
    }

    pub fn safe(mut self) -> Self {
        self.retry = RETRY_SAFE.to_string();
        self
    }

    pub fn never(mut self) -> Self {
        self.retry = RETRY_NEVER.to_string();
        self
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "anyprofile:{}: {}", self.code, self.msg)
    }
}

impl std::error::Error for AppError {}

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("not found")]
    NotFound,
    #[error("secret not found")]
    SecretNotFound,
    #[error("the key of the secrets file is missing from the system keychain")]
    VaultKeyLost,
    #[error("folder name already exists")]
    FolderNameTaken,
    #[error("the database is from a newer version of AnyProfile")]
    NewerDatabase,
    #[error(
        "legacy Apostate data requires a verified AnyBrowser migration; database was not migrated"
    )]
    LegacyEngineMigrationBlocked,
    #[error("{0}")]
    InvalidInput(String),
    #[error("sqlite: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, StorageError>;
