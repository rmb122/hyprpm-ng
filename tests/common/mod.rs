use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tempfile::TempDir;

pub struct Fixture {
    pub root: TempDir,
    env: BTreeMap<String, String>,
    server: Option<Child>,
}

impl Fixture {
    pub fn new() -> Self {
        let root = tempfile::Builder::new()
            .prefix("hyprpm test ")
            .tempdir()
            .unwrap();
        let path = root.path();
        fs::create_dir_all(path.join("bin")).unwrap();
        let tools = path.join("tools.py");
        fs::write(&tools, include_str!("../fixtures/tools.py")).unwrap();
        fs::set_permissions(&tools, fs::Permissions::from_mode(0o755)).unwrap();
        for name in ["Hyprland", "hyprctl", "pkg-config", "c++", "cc"] {
            symlink(&tools, path.join("bin").join(name)).unwrap();
        }
        let mut env = BTreeMap::from([
            ("HOME".into(), path.to_str().unwrap().into()),
            ("HYPRPM_TEST_ROOT".into(), path.to_str().unwrap().into()),
            (
                "PATH".into(),
                format!("{}:/usr/bin:/bin", path.join("bin").display()),
            ),
            (
                "HYPRLAND_INSTANCE_SIGNATURE".into(),
                "fixture-instance".into(),
            ),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
            ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
            ("GIT_ALLOW_PROTOCOL".into(), "file".into()),
            ("GIT_AUTHOR_NAME".into(), "Test".into()),
            ("GIT_AUTHOR_EMAIL".into(), "test@example.invalid".into()),
            ("GIT_COMMITTER_NAME".into(), "Test".into()),
            ("GIT_COMMITTER_EMAIL".into(), "test@example.invalid".into()),
        ]);
        for (name, folder) in [
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_CACHE_HOME", "cache"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_RUNTIME_DIR", "runtime"),
        ] {
            fs::create_dir_all(path.join(folder)).unwrap();
            env.insert(name.into(), path.join(folder).to_str().unwrap().into());
        }
        let mut fixture = Self {
            root,
            env,
            server: None,
        };
        fixture.file("headers/include/hyprland/src/version.h", "fixture headers");
        fixture.file(
            "headers/include/hyprland/src/plugins/PluginAPI.hpp",
            "fixture API",
        );
        fixture.file("headers/include/hyprland/src/extra.hpp", "dependency A");
        fixture.file("headers/lib/pkgconfig/hyprland.pc", "fixture pkg-config");
        fixture.file("header-commit", "1111111111111111111111111111111111111111");
        let version = json!({"version":"1.0", "commit":"1111111111111111111111111111111111111111", "abiHash":"1111111111111111111111111111111111111111_aq_0.16_hu_0.14_hg_0.7_hc_0.1_hlg_0.6", "commits":"5000"});
        fixture.json("installed.json", &version);
        fixture.json("running.json", &version);
        fixture.server = Some(
            fixture
                .command("python3")
                .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/plugin_server.py"))
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap(),
        );
        fixture.wait_for("server-ready");
        fixture
    }

    pub fn file(&self, name: impl AsRef<Path>, value: &str) {
        let path = self.root.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, value).unwrap();
    }

    pub fn json(&self, name: impl AsRef<Path>, value: &Value) {
        self.file(name, &serde_json::to_string(value).unwrap());
    }

    pub fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .envs(&self.env)
            .current_dir(self.root.path());
        command
    }

    pub fn cli(&self) -> Command {
        self.command(env!("CARGO_BIN_EXE_hyprpm-ng"))
    }

    pub fn run(&self, args: &[&str]) -> Output {
        self.cli().args(args).output().unwrap()
    }

    pub fn git(&self, repo: &Path, args: &[&str]) -> String {
        let output = self
            .command("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .output()
            .unwrap();
        success(&output);
        String::from_utf8(output.stdout).unwrap().trim().into()
    }

    pub fn repo(&self, name: &str) -> PathBuf {
        let repo = self.root.path().join(name);
        fs::create_dir_all(&repo).unwrap();
        self.git(&repo, &["init", "-b", "main"]);
        repo
    }

    pub fn commit(&self, repo: &Path) -> String {
        self.git(repo, &["add", "."]);
        self.git(repo, &["commit", "-m", "test: fixture"]);
        self.git(repo, &["rev-parse", "HEAD"])
    }

    pub fn manifest(&self, repo: &Path, names: &[(&str, Value)], pins: Value) {
        let mut manifest = serde_json::Map::new();
        manifest.insert(
            "repository".into(),
            json!({"name":"fixture", "commit_pins":pins}),
        );
        for (name, data) in names {
            manifest.insert((*name).into(), data.clone());
        }
        fs::write(
            repo.join("hyprpm.toml"),
            toml::to_string(&manifest).unwrap(),
        )
        .unwrap();
    }

    pub fn config(&self, repo: &Path, names: &[&str]) {
        let config = json!({"repositories":{"fixture":{"url":format!("file://{}",repo.display()), "plugins":names}}});
        self.file(
            "config/hyprpm-ng/config.toml",
            &toml::to_string(&config).unwrap(),
        );
    }

    pub fn snapshot(&self) -> Value {
        serde_json::from_slice(
            &fs::read(self.root.path().join("data/hyprpm-ng/snapshot.json")).unwrap(),
        )
        .unwrap()
    }

    pub fn session(&self) -> Value {
        let path = fs::read_dir(self.root.path().join("runtime/hyprpm-ng"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    pub fn ipc(&self) -> Vec<Vec<String>> {
        fs::read_to_string(self.root.path().join("ipc.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    pub fn clear_ipc(&self) {
        self.file("ipc.jsonl", "");
    }

    pub fn wait_for(&self, name: &str) {
        let start = Instant::now();
        while !self.root.path().join(name).exists() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "timed out waiting for {name}"
            );
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(server) = &mut self.server {
            let _ = server.kill();
            let _ = server.wait();
        }
        if let Ok(entries) = fs::read_dir(self.root.path().join("runtime/hyprpm-ng")) {
            for entry in entries.flatten() {
                if let Ok(bytes) = fs::read(entry.path())
                    && let Ok(state) = serde_json::from_slice::<Value>(&bytes)
                    && let Some(path) = state["ipc_directory"].as_str()
                    && path.starts_with("/tmp/hyprpm-ng-ipc-")
                {
                    let _ = fs::remove_dir_all(path);
                }
            }
        }
    }
}

pub fn success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

pub fn plugin(name: &str, version: u32, fail_load: bool) -> Value {
    let payload =
        serde_json::to_string(&json!({"name":name,"version":version,"fail":fail_load})).unwrap();
    json!({"output":format!("{name}.so"),"build":[format!("printf '%s' {} > {name}.so", shell_words::quote(&payload))]})
}
