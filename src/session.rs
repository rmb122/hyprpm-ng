use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};

use crate::{
    build::validate_artifact,
    hyprland::{self, Plugin, Version},
    ipc::{self, PluginReply},
    paths::Paths,
    plugin_paths,
    process::Runner,
    state::{self, Loaded, PendingLoad, Session, Snapshot},
};

struct Loader<'a> {
    runner: &'a Runner,
    path: &'a Path,
    session: Session,
}

impl Loader<'_> {
    fn save(&self) -> Result<()> {
        state::write(self.path, &self.session)
    }

    fn alias(&mut self, artifact: &Path) -> Result<PathBuf> {
        if self.session.ipc_directory.is_none() {
            self.session.ipc_directory = Some(plugin_paths::directory()?);
            self.save()?;
        }
        plugin_paths::alias(self.session.ipc_directory.as_ref().unwrap(), artifact)
    }

    fn resolve_pending(&mut self, actual: &[Plugin]) -> Result<()> {
        let Some(pending) = &self.session.pending else {
            return Ok(());
        };
        let candidates: Vec<_> = actual
            .iter()
            .filter(|p| p.name == pending.plugin && !pending.before_handles.contains(&p.handle))
            .collect();
        ensure!(
            candidates.len() == 1,
            "Load of {} is pending or its result is unknown. Complete the permission prompt and run reload again; no other plugins were changed",
            pending.plugin
        );
        let loaded = Loaded {
            plugin: pending.plugin.clone(),
            path: pending.path.clone(),
            ipc_path: pending.ipc_path.clone(),
            handle: candidates[0].handle.clone(),
        };
        let mut confirmed = self.session.clone();
        confirmed.loaded.push(loaded);
        confirmed.pending = None;
        state::write(self.path, &confirmed)?;
        self.session = confirmed;
        Ok(())
    }

    fn unload(&mut self, loaded: &Loaded) -> Result<()> {
        let reply = ipc::plugin_command(self.runner, "unload", &loaded.ipc_path);
        let actual = hyprland::plugins(self.runner)?;
        let remains = actual.iter().any(|p| p.handle == loaded.handle);
        if !remains {
            self.session.loaded.retain(|p| p.path != loaded.path);
            self.save()?;
        }
        reply?.confirmed()?;
        ensure!(
            !remains,
            "Hyprland still reports {} as loaded after unloading",
            loaded.plugin
        );
        Ok(())
    }

    fn load(&mut self, plugin: &str, path: &Path) -> Result<()> {
        ensure!(
            self.session.pending.is_none(),
            "An earlier load is still pending"
        );
        let before = hyprland::plugins(self.runner)?;
        ensure!(
            !before.iter().any(|p| p.name == plugin),
            "Plugin {plugin} is already loaded outside this operation"
        );
        let ipc_path = self.alias(path)?;
        // A disconnected client does not cancel Hyprland's permission promise.
        self.session.pending = Some(PendingLoad {
            plugin: plugin.into(),
            path: path.into(),
            ipc_path: ipc_path.clone(),
            before_handles: before.iter().map(|p| p.handle.clone()).collect(),
        });
        self.save()?;
        match ipc::plugin_command(self.runner, "load", &ipc_path) {
            Err(error) => {
                // No request was sent. Connection setup failures are definitive.
                self.session.pending = None;
                self.save()?;
                return Err(error);
            }
            Ok(PluginReply::Rejected(message)) => {
                self.session.pending = None;
                self.save()?;
                bail!("{message}");
            }
            Ok(PluginReply::Uncertain(message)) => {
                let actual = hyprland::plugins(self.runner).with_context(|| message.clone())?;
                return self.resolve_pending(&actual).context(message);
            }
            Ok(PluginReply::Accepted) => {}
        }
        let actual = hyprland::plugins(self.runner)?;
        self.resolve_pending(&actual)
    }

    fn restore(&mut self, old: &[Loaded]) -> Result<()> {
        ensure!(
            self.session.pending.is_none(),
            "A load is still pending; recovery cannot be confirmed"
        );
        let mut failures = Vec::new();
        for loaded in self.session.loaded.clone() {
            if !old.iter().any(|p| p.path == loaded.path)
                && let Err(error) = self.unload(&loaded)
            {
                failures.push(format!("unload {}: {error:#}", loaded.plugin));
            }
        }
        let actual =
            hyprland::plugins(self.runner).context("Cannot verify session during recovery")?;
        self.session.loaded.retain(|owned| {
            actual
                .iter()
                .any(|p| p.handle == owned.handle && p.name == owned.plugin)
        });
        self.save()?;
        for loaded in old {
            if !self.session.loaded.iter().any(|p| p.path == loaded.path)
                && let Err(error) = self.load(&loaded.plugin, &loaded.path)
            {
                failures.push(format!("restore {}: {error:#}", loaded.plugin));
                if self.session.pending.is_some() {
                    break;
                }
            }
        }
        ensure!(failures.is_empty(), "{}", failures.join("; "));
        Ok(())
    }
}

pub fn reload(paths: &Paths, runner: &Runner) -> Result<usize> {
    let _lock = paths.lock()?;
    let instance = hyprland::instance()?;
    let snapshot: Snapshot =
        state::read(&paths.snapshot()).context("No usable snapshot; run hyprpm-ng update first")?;
    let running = Version::running(runner)?;
    ensure!(
        snapshot.abi == running.abi,
        "Plugin ABI does not match this running session\n  built: {}\n  running: {}\nRestart Hyprland after updating it, or rebuild for the installed version",
        snapshot.abi,
        running.abi
    );
    for artifact in &snapshot.artifacts {
        validate_artifact(paths, artifact)?;
    }
    let session_path = paths.session(&instance)?;
    let session = state::read_optional::<Session>(&session_path)?.unwrap_or_default();
    let mut loader = Loader {
        runner,
        path: &session_path,
        session,
    };
    for loaded in &loader.session.loaded {
        ensure!(
            paths.is_artifact(&loaded.path),
            "Invalid recorded plugin path"
        );
        let directory = loader
            .session
            .ipc_directory
            .as_ref()
            .context("Missing IPC alias directory")?;
        ensure!(
            plugin_paths::alias(directory, &loaded.path)? == loaded.ipc_path,
            "Invalid recorded IPC alias"
        );
    }
    if let Some(pending) = &loader.session.pending {
        ensure!(
            paths.is_artifact(&pending.path),
            "Invalid pending plugin path"
        );
        let directory = loader
            .session
            .ipc_directory
            .as_ref()
            .context("Missing IPC alias directory")?;
        ensure!(
            plugin_paths::alias(directory, &pending.path)? == pending.ipc_path,
            "Invalid pending IPC alias"
        );
    }
    let actual = hyprland::plugins(runner)?;
    loader.resolve_pending(&actual)?;
    loader.session.loaded.retain(|owned| {
        actual
            .iter()
            .any(|p| p.name == owned.plugin && p.handle == owned.handle)
    });
    for artifact in &snapshot.artifacts {
        for present in actual.iter().filter(|p| p.name == artifact.plugin) {
            ensure!(
                loader
                    .session
                    .loaded
                    .iter()
                    .any(|owned| owned.handle == present.handle),
                "Plugin {} is already loaded by another manager; this tool will not unload it",
                artifact.plugin
            );
        }
    }
    let old = loader.session.loaded.clone();
    loader.save()?;
    let apply = (|| -> Result<()> {
        for loaded in old
            .iter()
            .filter(|old| !snapshot.artifacts.iter().any(|a| a.path == old.path))
        {
            println!("Unloading {}", loaded.plugin);
            loader.unload(loaded)?;
        }
        for artifact in &snapshot.artifacts {
            if !loader
                .session
                .loaded
                .iter()
                .any(|p| p.path == artifact.path)
            {
                println!("Loading {} (waiting for Hyprland's reply)", artifact.plugin);
                loader.load(&artifact.plugin, &artifact.path)?;
            }
        }
        Ok(())
    })();
    if let Err(error) = apply {
        if loader.session.pending.is_some() {
            bail!(
                "Reload is unresolved: {error:#}. The pending request was retained; the previous plugin set has not been restored"
            );
        }
        match loader.restore(&old) {
            Ok(()) => bail!("Reload failed: {error:#}. Previous plugin set restored"),
            Err(restore) => bail!(
                "Reload failed: {error:#}. Recovery incomplete: {restore:#}. Run status to inspect the actual session"
            ),
        }
    }
    Ok(snapshot.artifacts.len())
}
