use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use crate::{config::Repository, process::Runner, state};

#[derive(Debug, Deserialize)]
pub struct Manifest {
    #[serde(default)]
    pub repository: Metadata,
    #[serde(flatten)]
    pub plugins: BTreeMap<String, Plugin>,
}

#[derive(Debug, Default, Deserialize)]
pub struct Metadata {
    #[serde(default)]
    pub commit_pins: Vec<[String; 2]>,
}

#[derive(Debug, Deserialize)]
pub struct Plugin {
    pub build: Vec<String>,
    pub output: PathBuf,
    pub since_hyprland: Option<u64>,
}

impl Plugin {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.build.is_empty() && self.build.iter().all(|s| !s.trim().is_empty()),
            "Plugin has no build command"
        );
        ensure!(
            !self.output.as_os_str().is_empty()
                && self
                    .output
                    .components()
                    .all(|c| matches!(c, Component::Normal(_) | Component::CurDir)),
            "Plugin output must be a path inside its worktree"
        );
        Ok(())
    }
}

pub struct Checkout {
    cache: PathBuf,
    pub commit: String,
    pub manifest: Manifest,
}

fn git(cache: &Path) -> Command {
    let mut command = Command::new("git");
    command.arg("--git-dir").arg(cache);
    command
}

fn is_hash(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn resolve(runner: &Runner, cache: &Path, revision: &str) -> Result<String> {
    if is_hash(revision) {
        let output = runner.execute(
            git(cache).args([
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{revision}^{{commit}}"),
            ]),
            true,
            "cached commit lookup",
        )?;
        if output.status.success() {
            return Ok(String::from_utf8(output.stdout)?.trim().into());
        }
    }
    runner.run(
        git(cache).args([
            "fetch",
            "--depth=1",
            "--no-tags",
            "--progress",
            "--",
            "origin",
            revision,
        ]),
        "Git fetch",
    )?;
    Ok(runner
        .output(
            git(cache).args(["rev-parse", "FETCH_HEAD^{commit}"]),
            "fetched commit lookup",
        )?
        .trim()
        .into())
}

fn manifest(runner: &Runner, cache: &Path, commit: &str) -> Result<Manifest> {
    let text = runner.output(
        git(cache).args(["show", &format!("{commit}:hyprpm.toml")]),
        "plugin manifest lookup",
    )?;
    toml::from_str(&text).context("Invalid hyprpm.toml")
}

impl Checkout {
    pub fn fetch(
        runner: &Runner,
        cache_root: &Path,
        repo: &Repository,
        hyprland_commit: &str,
    ) -> Result<Self> {
        let cache = cache_root
            .join("git")
            .join(state::digest(repo.url.as_bytes()));
        if !cache.join("HEAD").exists() {
            fs::create_dir_all(&cache)?;
            runner.run(
                Command::new("git")
                    .args(["init", "--bare", "--quiet"])
                    .arg(&cache),
                "Git cache initialization",
            )?;
        }
        runner.run(
            git(&cache).args(["config", "remote.origin.url", &repo.url]),
            "Git remote configuration",
        )?;
        let mut commit = resolve(runner, &cache, repo.rev.as_deref().unwrap_or("HEAD"))?;
        let mut selected = manifest(runner, &cache, &commit)?;
        if repo.rev.is_none()
            && let Some(pin) = selected
                .repository
                .commit_pins
                .iter()
                .find(|pin| pin[0] == hyprland_commit)
        {
            ensure!(
                is_hash(&pin[1]),
                "Manifest commit pin is not a full Git commit hash"
            );
            commit = resolve(runner, &cache, &pin[1])?;
            selected = manifest(runner, &cache, &commit)?;
        }
        // Keep selected commits reachable even after removing their worktrees.
        runner.run(
            git(&cache).args(["update-ref", &format!("refs/hyprpm-ng/{commit}"), &commit]),
            "Git cache reference",
        )?;
        Ok(Self {
            cache,
            commit,
            manifest: selected,
        })
    }

    pub fn worktree(&self, runner: &Runner, path: &Path) -> Result<()> {
        runner.run(
            git(&self.cache).args(["worktree", "prune"]),
            "Git worktree cleanup",
        )?;
        runner.run(
            git(&self.cache)
                .args(["worktree", "add", "--detach", "--force"])
                .arg(path)
                .arg(&self.commit),
            "Git worktree checkout",
        )?;
        runner.run(
            Command::new("git").arg("-C").arg(path).args([
                "submodule",
                "update",
                "--init",
                "--recursive",
                "--depth=1",
                "--progress",
            ]),
            "Git submodule checkout",
        )?;
        Ok(())
    }
}
