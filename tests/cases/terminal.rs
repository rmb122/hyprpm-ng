use std::path::Path;

use serde_json::json;

use crate::common::{Fixture, plugin, success};

#[test]
fn real_git_credentials_can_read_the_foreground_terminal_and_ctrl_c_still_works() {
    let f = Fixture::new();
    let repo = f.repo("plugins");
    let mut definition = plugin("alpha", 1, false);
    let build = definition["build"][0].as_str().unwrap();
    definition["build"][0] = json!(format!(
        "printf 'protocol=https\\nhost=example.invalid\\n\\n' | git -c credential.helper= credential fill >/dev/null && {build}"
    ));
    f.manifest(&repo, &[("alpha", definition)], json!([]));
    f.commit(&repo);
    f.config(&repo, &["alpha"]);
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/credential_pty.py");
    success(
        &f.command("python3")
            .arg(&script)
            .arg(env!("CARGO_BIN_EXE_hyprpm-ng"))
            .arg("complete")
            .output()
            .unwrap(),
    );
    let published = f.snapshot();
    success(
        &f.command("python3")
            .arg(&script)
            .arg(env!("CARGO_BIN_EXE_hyprpm-ng"))
            .arg("interrupt")
            .output()
            .unwrap(),
    );
    assert_eq!(f.snapshot(), published);
}
