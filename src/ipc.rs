use std::{
    env,
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, ensure};

use crate::{hyprland, process::Runner};

pub enum PluginReply {
    Accepted,
    Rejected(String),
    Uncertain(String),
}

impl PluginReply {
    pub fn confirmed(self) -> Result<()> {
        match self {
            Self::Accepted => Ok(()),
            Self::Rejected(message) | Self::Uncertain(message) => anyhow::bail!("{message}"),
        }
    }
}

pub fn plugin_command(runner: &Runner, action: &str, path: &Path) -> Result<PluginReply> {
    runner.check()?;
    let path = path.to_str().context("IPC plugin path is not UTF-8")?;
    ensure!(
        !path.bytes().any(|c| c.is_ascii_whitespace() || c == 0),
        "IPC plugin path contains whitespace"
    );
    let socket =
        PathBuf::from(env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?)
            .join("hypr")
            .join(hyprland::instance()?)
            .join(".socket.sock");
    let mut stream = UnixStream::connect(&socket)
        .with_context(|| format!("Cannot connect to {}", socket.display()))?;
    // Permission prompts can outlive hyprctl's five-second receive timeout.
    // The short read timeout only allows cancellation checks, not request expiry.
    stream.set_read_timeout(Some(Duration::from_millis(100)))?;
    if let Err(error) = stream.write_all(format!("/plugin {action} {path}").as_bytes()) {
        return Ok(PluginReply::Uncertain(format!(
            "Plugin request write failed: {error}"
        )));
    }
    let mut reply = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        if let Err(error) = runner.check() {
            return Ok(PluginReply::Uncertain(error.to_string()));
        }
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(size) => reply.extend_from_slice(&buffer[..size]),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(error) => {
                return Ok(PluginReply::Uncertain(format!(
                    "Plugin reply was lost: {error}"
                )));
            }
        }
    }
    let reply = String::from_utf8_lossy(&reply).trim().to_string();
    Ok(if reply == "ok" {
        PluginReply::Accepted
    } else if !reply.is_empty() {
        PluginReply::Rejected(format!("Hyprland rejected plugin {action}: {reply}"))
    } else {
        PluginReply::Uncertain(format!(
            "Hyprland closed the connection without a definitive plugin result: {reply}"
        ))
    })
}
