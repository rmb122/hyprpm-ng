use anyhow::Result;

use crate::{
    build::validate_artifact,
    config::Config,
    headers,
    hyprland::{self, Version},
    paths::Paths,
    process::Runner,
    state::{self, Session, Snapshot},
};

pub fn show(paths: &Paths, runner: &Runner) -> Result<()> {
    let config = Config::read(&paths.config)?;
    let installed = Version::installed(runner)?;
    println!("Configuration: {}", paths.config.display());
    println!(
        "Installed Hyprland: {} ({})",
        installed.version, installed.abi
    );
    let headers = headers::check(runner, &installed);
    match &headers {
        Ok(headers) => println!("Headers: {} (ABI verified)", headers.path.display()),
        Err(error) => println!("Headers: check failed: {error:#}"),
    }
    let snapshot = state::read_optional::<Snapshot>(&paths.snapshot())?;
    let mut session = Session::default();
    let actual = if let Ok(instance) = hyprland::instance() {
        let running = Version::running(runner)?;
        println!("Running Hyprland: {} ({})", running.version, running.abi);
        if snapshot.as_ref().is_some_and(|s| s.abi != running.abi) {
            println!("Session: snapshot ABI differs; reload will refuse to apply it");
        }
        session = state::read_optional(&paths.session(&instance)?)?.unwrap_or_default();
        hyprland::plugins(runner)?
    } else {
        println!("Session: not connected");
        Vec::new()
    };
    if let Some(snapshot) = &snapshot {
        let matches = snapshot.config_digest == state::fingerprint(&config)?;
        println!("Configuration matches snapshot: {matches}");
        println!("Snapshot ABI: {}", snapshot.abi);
        for artifact in &snapshot.artifacts {
            let valid = validate_artifact(paths, artifact).is_ok();
            let active = actual.iter().find(|p| p.name == artifact.plugin);
            let state = match active {
                Some(active) => match session.loaded.iter().find(|p| p.handle == active.handle) {
                    Some(owned) if owned.path == artifact.path => "loaded",
                    Some(_) => "older artifact loaded",
                    None => "loaded externally",
                },
                None => "not loaded",
            };
            println!(
                "{}/{}: {}, artifact={}, commit={}",
                artifact.repository,
                artifact.plugin,
                state,
                if valid { "valid" } else { "missing or changed" },
                artifact.commit
            );
        }
    } else {
        println!("Snapshot: none; run hyprpm-ng update");
    }
    for plugin in &actual {
        if !snapshot
            .as_ref()
            .is_some_and(|s| s.artifacts.iter().any(|a| a.plugin == plugin.name))
        {
            let owner = if session.loaded.iter().any(|p| p.handle == plugin.handle) {
                "managed, absent from snapshot"
            } else {
                "external"
            };
            println!("Session plugin {}: {owner}", plugin.name);
        }
    }
    if let Some(pending) = &session.pending {
        println!(
            "Pending load: {} ({}); complete the permission prompt and run reload again",
            pending.plugin,
            pending.path.display()
        );
    }
    headers.map(|_| ())
}
