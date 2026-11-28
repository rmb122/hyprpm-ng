use std::{fs, process::Stdio, thread, time::Duration};

use nix::{
    sys::signal::{Signal, kill},
    unistd::Pid,
};
use serde_json::{Value, json};

use crate::common::{Fixture, plugin, success};

fn gated(name: &str, gate: &str) -> Value {
    let payload = serde_json::to_string(&json!({"name":name, "gate":gate})).unwrap();
    json!({"output":format!("{name}.so"), "build":[format!("printf '%s' {} > {name}.so",shell_words::quote(&payload))]})
}

#[test]
fn approval_after_hyprctls_timeout_is_still_awaited_and_confirmed() {
    let f = Fixture::new();
    let repo = f.repo("plugins");
    f.manifest(&repo, &[("alpha", gated("alpha", "approve"))], json!([]));
    f.commit(&repo);
    f.config(&repo, &["alpha"]);
    success(&f.run(&["update"]));
    let mut child = f
        .cli()
        .arg("reload")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    f.wait_for("waiting-approve");
    thread::sleep(Duration::from_millis(5300));
    assert!(
        child.try_wait().unwrap().is_none(),
        "permission request expired before the user replied"
    );
    f.file("approve", "");
    success(&child.wait_with_output().unwrap());
    assert!(f.session()["pending"].is_null());
    assert_eq!(f.session()["loaded"].as_array().unwrap().len(), 1);
    f.clear_ipc();
    success(&f.run(&["reload"]));
    assert!(!f.ipc().iter().any(|a| a[0] == "plugin"));
}

#[test]
fn cancelled_permission_request_is_retained_and_reconciled_after_late_approval() {
    let f = Fixture::new();
    let repo = f.repo("plugins");
    f.manifest(&repo, &[("alpha", gated("alpha", "later"))], json!([]));
    f.commit(&repo);
    f.config(&repo, &["alpha"]);
    success(&f.run(&["update"]));
    let child = f
        .cli()
        .arg("reload")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    f.wait_for("waiting-later");
    kill(Pid::from_raw(child.id() as i32), Signal::SIGINT).unwrap();
    let cancelled = child.wait_with_output().unwrap();
    assert!(!cancelled.status.success());
    assert!(!String::from_utf8_lossy(&cancelled.stderr).contains("Previous plugin set restored"));
    assert_eq!(f.session()["pending"]["plugin"], "alpha");
    f.clear_ipc();
    let unresolved = f.run(&["reload"]);
    assert!(!unresolved.status.success());
    assert!(
        !f.ipc().iter().any(|a| a[0] == "plugin"),
        "must not resend an unresolved load"
    );
    f.file("later", "");
    f.wait_for("resolved-later");
    f.clear_ipc();
    success(&f.run(&["reload"]));
    assert!(!f.ipc().iter().any(|a| a[0] == "plugin"));
    assert!(f.session()["pending"].is_null());
    f.config(&repo, &[]);
    success(&f.run(&["update"]));
    success(&f.run(&["reload"]));
    assert_eq!(
        fs::read_to_string(f.root.path().join("live.json")).unwrap(),
        "[]"
    );
}

#[test]
fn an_external_duplicate_is_rejected_before_unloading_the_managed_copy() {
    let f = Fixture::new();
    let repo = f.repo("plugins");
    f.manifest(&repo, &[("alpha", plugin("alpha", 1, false))], json!([]));
    f.commit(&repo);
    f.config(&repo, &["alpha"]);
    success(&f.run(&["update"]));
    success(&f.run(&["reload"]));
    let mut live: Value =
        serde_json::from_slice(&fs::read(f.root.path().join("live.json")).unwrap()).unwrap();
    live.as_array_mut()
        .unwrap()
        .push(json!({"name":"alpha", "handle":"external", "path":"/external.so"}));
    f.json("live.json", &live);
    f.manifest(&repo, &[("alpha", plugin("alpha", 2, false))], json!([]));
    f.commit(&repo);
    success(&f.run(&["update"]));
    f.clear_ipc();
    let conflict = f.run(&["reload"]);
    assert!(!conflict.status.success());
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("another manager"));
    assert!(!f.ipc().iter().any(|a| a[0] == "plugin"));
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(f.root.path().join("live.json")).unwrap())
            .unwrap(),
        live
    );
}

#[test]
fn whitespace_artifact_paths_use_the_same_ipc_alias_across_invocations() {
    let f = Fixture::new();
    let repo = f.repo("plugins");
    f.manifest(&repo, &[("alpha", plugin("alpha", 1, false))], json!([]));
    f.commit(&repo);
    f.config(&repo, &["alpha"]);
    success(&f.run(&["update"]));
    success(&f.run(&["reload"]));
    let session = f.session();
    let alias = session["loaded"][0]["ipc_path"].as_str().unwrap();
    let artifact = f.snapshot()["artifacts"][0]["path"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(artifact.contains(' '));
    assert!(!alias.contains(char::is_whitespace));
    assert_eq!(fs::read_link(alias).unwrap().to_str().unwrap(), artifact);
    success(&f.run(&["reload"]));
    f.config(&repo, &[]);
    success(&f.run(&["update"]));
    success(&f.run(&["reload"]));
    let commands: Vec<_> = f.ipc().into_iter().filter(|a| a[0] == "plugin").collect();
    assert_eq!(
        commands,
        vec![
            vec!["plugin", "load", alias],
            vec!["plugin", "unload", alias]
        ]
    );
}
