use std::fs;

use serde_json::json;

use crate::common::{Fixture, plugin, success};

#[test]
fn failed_environment_validation_cannot_seed_the_artifact_cache() {
    let f = Fixture::new();
    let repo = f.repo("plugins");
    let header = "headers/include/hyprland/src/version.h";
    f.file(header, "A");
    f.file("change-headers", "");
    let script = r#"from pathlib import Path; import os,json; root=Path(os.environ['HYPRPM_TEST_ROOT']); header=root/'headers/include/hyprland/src/version.h'; flag=root/'change-headers'; header.write_text('B') if flag.exists() else None; flag.unlink(missing_ok=True); Path('alpha.so').write_text(json.dumps({'name':'alpha','header':header.read_text()}))"#;
    f.manifest(&repo, &[("alpha", json!({"output":"alpha.so", "build":[format!("python3 -c {}",shell_words::quote(script))]}))], json!([]));
    f.commit(&repo);
    f.config(&repo, &["alpha"]);
    let failed = f.run(&["update"]);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("Build environment changed"));
    assert!(!f.root.path().join("cache/hyprpm-ng/artifacts").exists());
    assert!(!f.root.path().join("data/hyprpm-ng/snapshot.json").exists());
    f.file(header, "A");
    let retried = f.run(&["update"]);
    success(&retried);
    assert!(!String::from_utf8_lossy(&retried.stdout).contains("Reusing"));
    let artifact = &f.snapshot()["artifacts"][0];
    let built: serde_json::Value =
        serde_json::from_slice(&fs::read(artifact["path"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(built["header"], "A");
}

#[test]
fn a_dependency_header_patch_rebuilds_even_when_the_abi_is_unchanged() {
    let f = Fixture::new();
    let repo = f.repo("plugins");
    f.manifest(&repo, &[("alpha", plugin("alpha", 1, false))], json!([]));
    f.commit(&repo);
    f.config(&repo, &["alpha"]);
    success(&f.run(&["update"]));
    let original = f.snapshot();
    f.file("headers/include/hyprland/src/extra.hpp", "dependency B");
    let patched = f.run(&["update"]);
    success(&patched);
    assert!(!String::from_utf8_lossy(&patched.stdout).contains("Reusing"));
    assert_eq!(original["abi"], f.snapshot()["abi"]);
    assert_ne!(
        original["artifacts"][0]["key"],
        f.snapshot()["artifacts"][0]["key"]
    );
}
