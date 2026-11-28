use std::{fs, path::Path, process::Command};

use anyhow::{Context, Result, ensure};

use crate::{
    config::Config,
    headers,
    hyprland::Version,
    paths::Paths,
    process::Runner,
    repository::Checkout,
    state::{self, Artifact, Snapshot},
};

fn cached(paths: &Paths, key: &str) -> Result<Option<Artifact>> {
    let Some(artifact) = state::read_optional::<Artifact>(
        &paths.cache.join("artifacts").join(format!("{key}.json")),
    )?
    else {
        return Ok(None);
    };
    if artifact.key == key
        && paths.is_artifact(&artifact.path)
        && let Ok(bytes) = fs::read(&artifact.path)
        && state::digest(&bytes) == artifact.checksum
    {
        return Ok(Some(artifact));
    }
    Ok(None)
}

pub fn validate_artifact(paths: &Paths, artifact: &Artifact) -> Result<()> {
    ensure!(
        paths.is_artifact(&artifact.path),
        "Invalid artifact path for {}",
        artifact.plugin
    );
    let bytes = fs::read(&artifact.path)
        .with_context(|| format!("Missing artifact for {}; run update", artifact.plugin))?;
    ensure!(
        state::digest(&bytes) == artifact.checksum,
        "Artifact for {} changed; run update",
        artifact.plugin
    );
    Ok(())
}

fn save_artifact(
    paths: &Paths,
    alias: &str,
    name: &str,
    commit: &str,
    key: &str,
    source: &Path,
) -> Result<Artifact> {
    let root = paths.data.join("artifacts");
    fs::create_dir_all(&root)?;
    let directory = tempfile::Builder::new()
        .prefix(&format!("{}-", &key[..16]))
        .tempdir_in(root)?;
    let path = directory.path().join("plugin.so");
    fs::copy(source, &path)?;
    fs::File::open(&path)?.sync_all()?;
    let artifact = Artifact {
        repository: alias.into(),
        plugin: name.into(),
        commit: commit.into(),
        key: key.into(),
        checksum: state::digest(&fs::read(&path)?),
        path,
    };
    // Published artifacts are immutable; loaded shared objects keep their original inode.
    let _ = directory.keep();
    Ok(artifact)
}

pub fn update(paths: &Paths, runner: &Runner) -> Result<()> {
    let _lock = paths.lock()?;
    let config = Config::read(&paths.config)?;
    let installed = Version::installed(runner)?;
    println!(
        "Checking headers for Hyprland {} ({})",
        installed.version, installed.commit
    );
    let headers = headers::check(runner, &installed)?;
    println!("Verified headers: {}", headers.path.display());
    let work_root = paths.cache.join("builds");
    fs::create_dir_all(&work_root)?;
    let mut artifacts = Vec::new();
    let mut built = Vec::new();
    for (alias, repo) in &config.repositories {
        if repo.plugins.is_empty() {
            continue;
        }
        println!("Fetching {alias}");
        let checkout = Checkout::fetch(runner, &paths.cache, repo, &installed.commit)
            .with_context(|| format!("Cannot resolve repository {alias}"))?;
        println!("Selected {alias} at {}", checkout.commit);
        let mut pending = Vec::new();
        for name in &repo.plugins {
            let plugin = checkout.manifest.plugins.get(name).with_context(|| {
                format!(
                    "Plugin {name} is absent from {alias} at {}",
                    checkout.commit
                )
            })?;
            plugin
                .validate()
                .with_context(|| format!("Invalid plugin {alias}/{name}"))?;
            if let (Some(minimum), Some(count)) = (plugin.since_hyprland, installed.commit_count())
            {
                ensure!(
                    count >= minimum,
                    "Plugin {name} requires a newer Hyprland (commit count {minimum}, installed {count})"
                );
            }
            let key = state::fingerprint(&(&repo.url, name, &checkout.commit, &headers.key))?;
            if let Some(mut artifact) = cached(paths, &key)? {
                artifact.repository = alias.clone();
                println!("Reusing {alias}/{name}");
                artifacts.push(artifact);
            } else {
                pending.push((name, plugin, key));
            }
        }
        if pending.is_empty() {
            continue;
        }
        let directory = tempfile::Builder::new()
            .prefix("build-")
            .tempdir_in(&work_root)?;
        let worktree = directory.path().join("source");
        checkout.worktree(runner, &worktree)?;
        for (name, plugin, key) in pending {
            println!("Building {alias}/{name}");
            for step in &plugin.build {
                println!("  $ {step}");
                runner.run(
                    Command::new("/bin/sh")
                        .args(["-c", step])
                        .current_dir(&worktree),
                    &format!("Build of {alias}/{name}"),
                )?;
            }
            let output = worktree
                .join(&plugin.output)
                .canonicalize()
                .with_context(|| {
                    format!(
                        "Build produced no {} for {alias}/{name}",
                        plugin.output.display()
                    )
                })?;
            ensure!(
                output.starts_with(worktree.canonicalize()?) && output.is_file(),
                "Output for {alias}/{name} is not a file inside its worktree"
            );
            let artifact = save_artifact(paths, alias, name, &checkout.commit, &key, &output)?;
            built.push(artifact.clone());
            artifacts.push(artifact);
        }
    }
    // Keep the declared order even when some plugins were reused from the cache.
    let order: Vec<_> = config
        .repositories
        .values()
        .flat_map(|r| r.plugins.iter())
        .collect();
    artifacts.sort_by_key(|a| order.iter().position(|name| **name == a.plugin).unwrap());
    runner.check()?;
    headers.unchanged(runner)?;
    runner.check()?;
    // Only validated builds may become reusable. Failed batches leave no new indexes.
    for artifact in built {
        state::write(
            &paths
                .cache
                .join("artifacts")
                .join(format!("{}.json", artifact.key)),
            &artifact,
        )?;
    }
    let snapshot = Snapshot {
        config_digest: state::fingerprint(&config)?,
        abi: headers.abi,
        header: headers.path,
        artifacts,
    };
    state::write(&paths.snapshot(), &snapshot)?;
    println!(
        "Published {} plugin(s). Run hyprpm-ng reload to apply.",
        snapshot.artifacts.len()
    );
    Ok(())
}
