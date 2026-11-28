#[path = "cases/cache.rs"]
mod cache_regressions;
mod common;
#[path = "cases/session.rs"]
mod session_regressions;
#[path = "cases/terminal.rs"]
mod terminal_regressions;

use std::{
    fs,
    process::Stdio,
    thread,
    time::{Duration, Instant},
};

use common::{Fixture, plugin, success};
use nix::{
    sys::signal::{Signal, kill},
    unistd::Pid,
};
use serde_json::json;

#[test]
fn pinned_commit_uses_its_own_manifest_and_submodule_and_reuses_artifacts() {
    let f = Fixture::new();
    let module = f.repo("submodule");
    fs::write(module.join("value"), "old").unwrap();
    f.commit(&module);
    let repo = f.repo("plugins");
    f.git(
        &repo,
        &["submodule", "add", module.to_str().unwrap(), "module"],
    );
    let mut old = plugin("alpha", 1, false);
    old["build"][0] = json!(format!(
        "test \"$(cat module/value)\" = old && {}",
        old["build"][0].as_str().unwrap()
    ));
    f.manifest(
        &repo,
        &[
            ("alpha", old),
            ("unused", json!({"output":"unused.so","build":["exit 72"]})),
        ],
        json!([]),
    );
    let pinned = f.commit(&repo);
    fs::write(module.join("value"), "new").unwrap();
    f.commit(&module);
    f.git(&repo.join("module"), &["pull"]);
    f.manifest(
        &repo,
        &[("alpha", json!({"output":"alpha.so","build":["exit 73"]}))],
        json!([["1111111111111111111111111111111111111111", pinned]]),
    );
    f.commit(&repo);
    f.config(&repo, &["alpha"]);
    success(&f.run(&["update"]));
    let first = f.snapshot();
    assert_eq!(first["artifacts"][0]["commit"], pinned);
    let repeated = f.run(&["update"]);
    success(&repeated);
    assert!(String::from_utf8_lossy(&repeated.stdout).contains("Reusing fixture/alpha"));
    assert_eq!(first, f.snapshot());
    let cache = fs::read_dir(f.root.path().join("cache/hyprpm-ng/git"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(f.git(&cache, &["rev-list", "--count", &pinned]), "1");
    assert!(f.ipc().is_empty(), "update must never load plugins");
}

#[test]
fn failed_build_with_stale_output_does_not_publish_a_partial_snapshot() {
    let f = Fixture::new();
    let repo = f.repo("plugins");
    f.manifest(
        &repo,
        &[
            ("alpha", plugin("alpha", 1, false)),
            ("beta", plugin("beta", 1, false)),
        ],
        json!([]),
    );
    f.commit(&repo);
    f.config(&repo, &["alpha", "beta"]);
    success(&f.run(&["update"]));
    let previous = f.snapshot();
    fs::write(repo.join("beta.so"), "stale output").unwrap();
    f.manifest(
        &repo,
        &[
            ("alpha", plugin("alpha", 2, false)),
            ("beta", json!({"output":"beta.so","build":["exit 9"]})),
        ],
        json!([]),
    );
    f.commit(&repo);
    let failed = f.run(&["update"]);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("Build of fixture/beta failed"));
    assert_eq!(previous, f.snapshot());
    for artifact in previous["artifacts"].as_array().unwrap() {
        assert!(std::path::Path::new(artifact["path"].as_str().unwrap()).exists());
    }
}

#[test]
fn mismatched_headers_stop_before_fetching_and_missing_headers_are_reported() {
    let f = Fixture::new();
    let repo = f.repo("plugins");
    f.config(&repo, &["alpha"]);
    f.file("header-commit", "wrong-commit");
    let failed = f.run(&["update"]);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("Header ABI mismatch"));
    assert!(!f.root.path().join("cache/hyprpm-ng/git").exists());
    fs::remove_file(f.root.path().join("headers/include/hyprland/src/version.h")).unwrap();
    assert!(!f.run(&["update"]).status.success());
}

#[test]
fn explicit_revision_overrides_pins_and_compiler_flags_invalidate_the_cache() {
    let f = Fixture::new();
    let repo = f.repo("plugins");
    f.manifest(&repo, &[("alpha", plugin("alpha", 1, false))], json!([]));
    let old = f.commit(&repo);
    f.manifest(
        &repo,
        &[("alpha", plugin("alpha", 2, false))],
        json!([["1111111111111111111111111111111111111111", old]]),
    );
    let head = f.commit(&repo);
    f.config(&repo, &["alpha"]);
    let path = f.root.path().join("config/hyprpm-ng/config.toml");
    let mut config: toml::Value = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    config["repositories"]["fixture"]
        .as_table_mut()
        .unwrap()
        .insert("rev".into(), toml::Value::String(head.clone()));
    fs::write(path, toml::to_string(&config).unwrap()).unwrap();
    success(&f.run(&["update"]));
    let first = f.snapshot();
    assert_eq!(first["artifacts"][0]["commit"], head);
    success(
        &f.cli()
            .args(["update"])
            .env("CXXFLAGS", "-O1")
            .output()
            .unwrap(),
    );
    assert_ne!(
        first["artifacts"][0]["path"],
        f.snapshot()["artifacts"][0]["path"]
    );
}

#[test]
fn reload_from_startup_is_idempotent_and_notifications_are_independent() {
    let f = Fixture::new();
    let repo = f.repo("plugins");
    f.manifest(&repo, &[("alpha", plugin("alpha", 1, false))], json!([]));
    f.commit(&repo);
    f.config(&repo, &["alpha"]);
    success(&f.run(&["update"]));
    success(
        &f.cli()
            .args(["reload", "-n"])
            .stdin(Stdio::null())
            .output()
            .unwrap(),
    );
    assert!(
        f.ipc()
            .iter()
            .any(|args| args.first().map(String::as_str) == Some("notify"))
    );
    f.clear_ipc();
    f.file("fail-notify", "");
    let repeated = f.run(&["reload", "--notify"]);
    success(&repeated);
    assert!(String::from_utf8_lossy(&repeated.stderr).contains("notification rejected"));
    assert!(
        !f.ipc()
            .iter()
            .any(|args| args.first().map(String::as_str) == Some("plugin"))
    );
    success(&f.run(&["status"]));
}

#[test]
fn failed_reload_restores_previous_plugins_and_only_update_changes_the_snapshot() {
    let f = Fixture::new();
    let repo = f.repo("plugins");
    f.manifest(
        &repo,
        &[
            ("alpha", plugin("alpha", 1, false)),
            ("beta", plugin("beta", 1, false)),
        ],
        json!([]),
    );
    f.commit(&repo);
    f.config(&repo, &["alpha", "beta"]);
    success(&f.run(&["update"]));
    success(&f.run(&["reload"]));
    let old = f.snapshot();
    f.manifest(
        &repo,
        &[
            ("alpha", plugin("alpha", 2, false)),
            ("beta", plugin("beta", 2, true)),
        ],
        json!([]),
    );
    f.commit(&repo);
    f.clear_ipc();
    success(&f.run(&["update"]));
    assert!(f.ipc().is_empty());
    let new = f.snapshot();
    let failed = f.run(&["reload"]);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("Previous plugin set restored"));
    let live: serde_json::Value =
        serde_json::from_slice(&fs::read(f.root.path().join("live.json")).unwrap()).unwrap();
    let mut actual: Vec<_> = live
        .as_array()
        .unwrap()
        .iter()
        .map(|p| fs::canonicalize(p["path"].as_str().unwrap()).unwrap())
        .collect();
    let mut expected: Vec<_> = old["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| fs::canonicalize(a["path"].as_str().unwrap()).unwrap())
        .collect();
    actual.sort();
    expected.sort();
    assert_eq!(actual, expected);
    assert_eq!(new, f.snapshot());
    assert!(
        f.ipc()
            .iter()
            .any(|args| args.first().map(String::as_str) == Some("notify")),
        "errors notify without -n"
    );
}

#[test]
fn abi_mismatch_and_external_plugin_conflict_do_not_unload_anything() {
    let f = Fixture::new();
    let repo = f.repo("plugins");
    f.manifest(&repo, &[("alpha", plugin("alpha", 1, false))], json!([]));
    f.commit(&repo);
    f.config(&repo, &["alpha"]);
    success(&f.run(&["update"]));
    f.file("fail-version", "");
    let unavailable = f.run(&["reload"]);
    assert!(!unavailable.status.success());
    assert!(
        String::from_utf8_lossy(&unavailable.stderr).contains("fixture IPC socket is unavailable")
    );
    fs::remove_file(f.root.path().join("fail-version")).unwrap();
    let running = json!({"version":"old","commit":"old","abiHash":"old-abi"});
    f.json("running.json", &running);
    assert!(!f.run(&["reload"]).status.success());
    assert!(
        !f.ipc()
            .iter()
            .any(|args| args.first().map(String::as_str) == Some("plugin"))
    );
    fs::copy(
        f.root.path().join("installed.json"),
        f.root.path().join("running.json"),
    )
    .unwrap();
    f.json(
        "live.json",
        &json!([{"name":"alpha","handle":"external","path":"/external.so"}]),
    );
    f.clear_ipc();
    let conflict = f.run(&["reload"]);
    assert!(!conflict.status.success());
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("another manager"));
    assert!(
        !f.ipc()
            .iter()
            .any(|args| args.first().map(String::as_str) == Some("plugin"))
    );
}

#[test]
fn recovery_observes_an_unload_that_succeeded_before_ipc_verification_failed() {
    let f = Fixture::new();
    let repo = f.repo("plugins");
    f.manifest(&repo, &[("alpha", plugin("alpha", 1, false))], json!([]));
    f.commit(&repo);
    f.config(&repo, &["alpha"]);
    success(&f.run(&["update"]));
    success(&f.run(&["reload"]));
    let old = f.snapshot();
    f.manifest(&repo, &[("alpha", plugin("alpha", 2, false))], json!([]));
    f.commit(&repo);
    success(&f.run(&["update"]));
    f.file("fail-list-after-unload", "");
    let failed = f.run(&["reload"]);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("Previous plugin set restored"));
    let live: serde_json::Value =
        serde_json::from_slice(&fs::read(f.root.path().join("live.json")).unwrap()).unwrap();
    assert_eq!(
        fs::canonicalize(live[0]["path"].as_str().unwrap()).unwrap(),
        std::path::PathBuf::from(old["artifacts"][0]["path"].as_str().unwrap())
    );
}

#[test]
fn removing_a_plugin_requires_update_then_reload_and_keeps_other_plugins() {
    let f = Fixture::new();
    let repo = f.repo("plugins");
    f.manifest(&repo, &[("alpha", plugin("alpha", 1, false))], json!([]));
    f.commit(&repo);
    f.config(&repo, &["alpha"]);
    success(&f.run(&["update"]));
    success(&f.run(&["reload"]));
    f.config(&repo, &[]);
    f.clear_ipc();
    success(&f.run(&["reload"]));
    assert!(
        !f.ipc()
            .iter()
            .any(|args| args.first().map(String::as_str) == Some("plugin"))
    );
    let mut live: serde_json::Value =
        serde_json::from_slice(&fs::read(f.root.path().join("live.json")).unwrap()).unwrap();
    live.as_array_mut()
        .unwrap()
        .push(json!({"name":"external","handle":"999","path":"/external.so"}));
    f.json("live.json", &live);
    success(&f.run(&["update"]));
    success(&f.run(&["reload"]));
    let live: serde_json::Value =
        serde_json::from_slice(&fs::read(f.root.path().join("live.json")).unwrap()).unwrap();
    assert_eq!(
        live,
        json!([{"name":"external","handle":"999","path":"/external.so"}])
    );
}

#[test]
fn cancellation_kills_build_descendants_and_releases_the_operation_lock() {
    let f = Fixture::new();
    let repo = f.repo("plugins");
    f.manifest(&repo, &[("alpha", plugin("alpha", 1, false))], json!([]));
    f.commit(&repo);
    f.config(&repo, &["alpha"]);
    success(&f.run(&["update"]));
    let previous = f.snapshot();
    let script =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/long_build.py");
    f.manifest(&repo,&[("alpha",json!({"output":"alpha.so","build":[format!("python3 {}",shell_words::quote(script.to_str().unwrap()))]}))],json!([]));
    f.commit(&repo);
    let mut child = f
        .cli()
        .arg("update")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    f.wait_for("build-child");
    let busy = f.run(&["update"]);
    assert!(!busy.status.success());
    assert!(String::from_utf8_lossy(&busy.stderr).contains("Another hyprpm-ng operation"));
    kill(Pid::from_raw(child.id() as i32), Signal::SIGINT).unwrap();
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(!status.success());
            break;
        }
        if start.elapsed() > Duration::from_secs(5) {
            child.kill().unwrap();
            panic!("interrupted build did not exit");
        }
        thread::sleep(Duration::from_millis(20));
    }
    let descendant = fs::read_to_string(f.root.path().join("build-child")).unwrap();
    assert!(
        !std::path::Path::new(&format!("/proc/{descendant}")).exists(),
        "build descendant survived"
    );
    assert_eq!(previous, f.snapshot());
    f.manifest(&repo, &[("alpha", plugin("alpha", 3, false))], json!([]));
    f.commit(&repo);
    success(&f.run(&["update"]));
}
