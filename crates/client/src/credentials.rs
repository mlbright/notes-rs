//! The credentials file, `$XDG_CONFIG_HOME/notes/credentials` (else
//! `~/.config/notes/credentials`): the server, the email and the API Token
//! of the one account the clients on this machine act for. It never holds the
//! password. It is JSON, readable only by its owner, and replaced whole.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Credentials {
    /// The base address, such as `https://notes.example.com`.
    pub server: String,
    pub email: String,
    pub token: String,
    /// ISO 8601, UTC, as the server wrote it.
    pub expires_at: String,
}

/// Where the file is, from the environment: `None` without a home.
pub fn path() -> Option<PathBuf> {
    config_home().map(|dir| dir.join("notes").join("credentials"))
}

/// `$XDG_CONFIG_HOME` when it is absolute (the XDG rule), else `~/.config`.
fn config_home() -> Option<PathBuf> {
    match std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
        Some(dir) if dir.is_absolute() => Some(dir),
        _ => std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|home| PathBuf::from(home).join(".config")),
    }
}

/// The file's credentials, or `None` when there is no file.
pub fn load(path: &Path) -> io::Result<Option<Credentials>> {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{} is not a credentials file: {e}", path.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Writes the file whole: to a new file beside it, readable by its owner
/// only, then renamed over it, so a reader sees the old file or the new one.
pub fn save(path: &Path, credentials: &Credentials) -> io::Result<()> {
    let dir = path.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the credentials path has no directory"))?;
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let temporary = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let _ = fs::remove_file(&temporary);
    let written = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temporary)?;
        let mut text = serde_json::to_string_pretty(credentials).map_err(io::Error::other)?;
        text.push('\n');
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}
