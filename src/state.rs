use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Artifact {
    pub repository: String,
    pub plugin: String,
    pub commit: String,
    pub key: String,
    pub path: PathBuf,
    pub checksum: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Snapshot {
    pub config_digest: String,
    pub abi: String,
    pub header: PathBuf,
    pub artifacts: Vec<Artifact>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Loaded {
    pub plugin: String,
    pub path: PathBuf,
    pub handle: String,
    pub ipc_path: PathBuf,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PendingLoad {
    pub plugin: String,
    pub path: PathBuf,
    pub ipc_path: PathBuf,
    pub before_handles: Vec<String>,
}

#[derive(Clone, Default, Debug, Deserialize, Serialize)]
pub struct Session {
    pub loaded: Vec<Loaded>,
    pub pending: Option<PendingLoad>,
    pub ipc_directory: Option<PathBuf>,
}

pub fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub fn fingerprint(value: &impl Serialize) -> Result<String> {
    Ok(digest(&serde_json::to_vec(value)?))
}

pub fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_slice(
        &fs::read(path).with_context(|| format!("Cannot read {}", path.display()))?,
    )
    .with_context(|| format!("Invalid state in {}", path.display()))
}

pub fn read_optional<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(data) => {
            Ok(Some(serde_json::from_slice(&data).with_context(|| {
                format!("Invalid state in {}", path.display())
            })?))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("Cannot read {}", path.display())),
    }
}

pub fn write(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path.parent().context("State path has no parent")?;
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut temp, value)?;
    writeln!(temp)?;
    temp.as_file().sync_all()?;
    temp.persist(path)
        .with_context(|| format!("Cannot publish {}", path.display()))?;
    File::open(parent)?.sync_all()?;
    Ok(())
}
