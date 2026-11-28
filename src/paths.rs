use std::{
    env,
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use fs2::FileExt;

pub struct Paths {
    pub config: PathBuf,
    pub cache: PathBuf,
    pub data: PathBuf,
}

fn xdg(name: &str, fallback: &str) -> Result<PathBuf> {
    let path = match env::var_os(name).filter(|v| !v.is_empty()) {
        Some(value) => PathBuf::from(value),
        None => PathBuf::from(env::var_os("HOME").context("HOME is not set")?).join(fallback),
    };
    ensure!(
        path.is_absolute(),
        "{name} must resolve to an absolute directory"
    );
    Ok(path.join("hyprpm-ng"))
}

impl Paths {
    pub fn discover() -> Result<Self> {
        Ok(Self {
            config: xdg("XDG_CONFIG_HOME", ".config")?.join("config.toml"),
            cache: xdg("XDG_CACHE_HOME", ".cache")?,
            data: xdg("XDG_DATA_HOME", ".local/share")?,
        })
    }

    pub fn snapshot(&self) -> PathBuf {
        self.data.join("snapshot.json")
    }

    pub fn lock(&self) -> Result<File> {
        fs::create_dir_all(&self.data)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.data.join("operation.lock"))?;
        file.try_lock_exclusive()
            .context("Another hyprpm-ng operation is running")?;
        Ok(file)
    }

    pub fn session(&self, instance: &str) -> Result<PathBuf> {
        let runtime =
            PathBuf::from(env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?);
        ensure!(runtime.is_absolute(), "XDG_RUNTIME_DIR must be absolute");
        Ok(runtime.join("hyprpm-ng").join(format!(
            "{}.json",
            crate::state::digest(instance.as_bytes())
        )))
    }

    pub fn is_artifact(&self, path: &Path) -> bool {
        path.is_absolute()
            && path.starts_with(self.data.join("artifacts"))
            && path
                .components()
                .all(|c| !matches!(c, std::path::Component::ParentDir))
    }
}
