//! jarvS: a local model reads one workspace and proposes exact changes; only
//! this crate touches the files, and only after the owner approves the bytes.

pub mod action;
pub mod agent;
pub mod config;
pub mod ollama;
pub mod proposal;
pub mod render;
pub mod store;
pub mod workspace;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// A message meant for the owner.
#[derive(Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

macro_rules! from_error {
    ($($t:ty),*) => {$(impl From<$t> for Error {
        fn from(e: $t) -> Self { Self(e.to_string()) }
    })*};
}
from_error!(std::io::Error, rusqlite::Error, serde_json::Error);

pub fn err<T>(message: impl Into<String>) -> Result<T> {
    Err(Error(message.into()))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
