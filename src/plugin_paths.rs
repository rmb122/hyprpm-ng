use std::{
    fs,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt, symlink},
    },
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use nix::unistd::geteuid;

use crate::state;

pub fn directory() -> Result<PathBuf> {
    // Hyprland tokenizes plugin paths on spaces, even when hyprctl received one argv.
    // Keep a private, whitespace-free alias directory stable for this session.
    Ok(tempfile::Builder::new()
        .prefix("hyprpm-ng-ipc-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")?
        .keep())
}

pub fn validate(directory: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(directory)?;
    ensure!(
        directory.parent() == Some(Path::new("/tmp"))
            && directory
                .file_name()
                .is_some_and(|n| n.as_bytes().starts_with(b"hyprpm-ng-ipc-"))
            && !directory
                .as_os_str()
                .as_bytes()
                .iter()
                .any(u8::is_ascii_whitespace)
            && metadata.is_dir()
            && metadata.uid() == geteuid().as_raw()
            && metadata.mode() & 0o077 == 0,
        "Invalid private IPC alias directory {}",
        directory.display()
    );
    Ok(())
}

pub fn alias(directory: &Path, artifact: &Path) -> Result<PathBuf> {
    validate(directory)?;
    let alias = directory.join(format!(
        "{}.so",
        state::digest(artifact.as_os_str().as_bytes())
    ));
    match symlink(artifact, &alias) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            ensure!(
                fs::read_link(&alias)? == artifact,
                "IPC alias points to a different artifact"
            );
        }
        Err(error) => return Err(error).context("Cannot create the plugin IPC alias"),
    }
    Ok(alias)
}
