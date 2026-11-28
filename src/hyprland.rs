use std::{env, process::Command};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use crate::process::Runner;

#[derive(Debug, Deserialize)]
pub struct Version {
    pub version: String,
    pub commit: String,
    #[serde(rename = "abiHash")]
    pub abi: String,
    #[serde(default)]
    pub commits: serde_json::Value,
}

impl Version {
    fn parse(output: &str) -> Result<Self> {
        let version: Self =
            serde_json::from_str(output).context("Invalid Hyprland version JSON")?;
        ensure!(
            !version.abi.is_empty() && !version.commit.is_empty(),
            "Hyprland returned an empty ABI or commit"
        );
        Ok(version)
    }

    pub fn installed(runner: &Runner) -> Result<Self> {
        Self::parse(&runner.output(
            Command::new("Hyprland").arg("--version-json"),
            "installed Hyprland version",
        )?)
    }

    pub fn running(runner: &Runner) -> Result<Self> {
        Self::parse(&runner.output(
            Command::new("hyprctl").args(["-j", "version"]),
            "running Hyprland version",
        )?)
    }

    pub fn commit_count(&self) -> Option<u64> {
        self.commits
            .as_u64()
            .or_else(|| self.commits.as_str()?.parse().ok())
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Plugin {
    pub name: String,
    pub handle: String,
}

pub fn instance() -> Result<String> {
    let instance = env::var("HYPRLAND_INSTANCE_SIGNATURE")
        .context("HYPRLAND_INSTANCE_SIGNATURE is not set; run reload inside Hyprland")?;
    ensure!(!instance.is_empty(), "HYPRLAND_INSTANCE_SIGNATURE is empty");
    Ok(instance)
}

pub fn plugins(runner: &Runner) -> Result<Vec<Plugin>> {
    serde_json::from_str(&runner.output(
        Command::new("hyprctl").args(["-j", "plugin", "list"]),
        "Hyprland plugin list",
    )?)
    .context("Invalid Hyprland plugin list JSON")
}

pub fn notify(runner: &Runner, success: bool, message: &str) {
    if env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return;
    }
    let (icon, color) = if success {
        ("5", "rgb(40a02b)")
    } else {
        ("3", "rgb(d20f39)")
    };
    let result = runner.output(
        Command::new("hyprctl").args(["notify", icon, "5000", color, message]),
        "desktop notification",
    );
    match result {
        Ok(output) if output.trim() == "ok" => {}
        Ok(output) => eprintln!("Warning: notification rejected: {}", output.trim()),
        Err(error) => eprintln!("Warning: could not send notification: {error:#}"),
    }
}
