use std::{collections::BTreeMap, env, fs, path::PathBuf, process::Command};

use anyhow::{Context, Result, ensure};
use serde::Serialize;

use crate::{hyprland::Version, process::Runner, state};

const PROBE: &str = "#include <hyprland/src/plugins/PluginAPI.hpp>\n";
const BUILD_ENV: &[&str] = &[
    "CC",
    "CXX",
    "CPPFLAGS",
    "CFLAGS",
    "CXXFLAGS",
    "LDFLAGS",
    "CPATH",
    "C_INCLUDE_PATH",
    "CPLUS_INCLUDE_PATH",
    "LIBRARY_PATH",
    "PKG_CONFIG_PATH",
    "PKG_CONFIG_LIBDIR",
    "PKG_CONFIG_SYSROOT_DIR",
    "CMAKE_PREFIX_PATH",
    "PATH",
];

#[derive(Serialize)]
struct Environment {
    values: BTreeMap<String, String>,
    cxx_version: String,
    cc_version: String,
    cflags: String,
}

pub struct Headers {
    pub path: PathBuf,
    pub abi: String,
    pub key: String,
}

fn compiler(name: &str, fallback: &str) -> Result<Command> {
    let value = env::var(name).unwrap_or_else(|_| fallback.into());
    let parts = shell_words::split(&value).with_context(|| format!("Invalid {name}"))?;
    let (program, args) = parts
        .split_first()
        .with_context(|| format!("{name} must not be empty"))?;
    let mut command = Command::new(program);
    command.args(args);
    Ok(command)
}

fn pkg_config(runner: &Runner, args: &[&str]) -> Result<String> {
    runner.output(
        Command::new("pkg-config").args(args).arg("hyprland"),
        "Hyprland pkg-config lookup",
    )
}

pub fn check(runner: &Runner, installed: &Version) -> Result<Headers> {
    let pc_dir = pkg_config(runner, &["--variable=pcfiledir"])?;
    let pc_path = PathBuf::from(pc_dir.trim()).join("hyprland.pc");
    let pc_bytes =
        fs::read(&pc_path).with_context(|| format!("Cannot read {}", pc_path.display()))?;
    let cflags = pkg_config(runner, &["--cflags", "--keep-system-cflags"])?;
    let mut flags = vec!["-std=c++23".to_string()];
    flags.extend(shell_words::split(&cflags).context("Invalid pkg-config compiler flags")?);
    for variable in ["CPPFLAGS", "CXXFLAGS"] {
        flags.extend(
            shell_words::split(&env::var(variable).unwrap_or_default())
                .with_context(|| format!("Invalid {variable}"))?,
        );
    }
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("probe.cpp");
    fs::write(&source, PROBE)?;

    // Ask the compiler which header it actually resolves, including environment search paths.
    let dependencies = runner.output(
        compiler("CXX", "c++")?
            .args(&flags)
            .args(["-M", "-MT", "probe"])
            .arg(&source),
        "header dependency probe",
    )?;
    let dependency_list = dependencies
        .split_once(':')
        .context("Invalid compiler dependency output")?
        .1
        .replace("\\\n", " ");
    let files = shell_words::split(&dependency_list)
        .context("Invalid compiler dependency paths")?
        .into_iter()
        .map(|file| {
            PathBuf::from(&file)
                .canonicalize()
                .with_context(|| format!("Cannot resolve compiler dependency {file}"))
        })
        .collect::<Result<Vec<_>>>()?;
    let path = files
        .iter()
        .find(|p| p.ends_with("hyprland/src/version.h"))
        .context("Compiler did not resolve hyprland/src/version.h")?
        .clone();
    let source = source.canonicalize()?;
    let dependencies = files
        .into_iter()
        .filter(|file| *file != source)
        .map(|file| {
            let bytes = fs::read(&file)
                .with_context(|| format!("Cannot read header dependency {}", file.display()))?;
            Ok((file, state::digest(&bytes)))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;

    let definitions = runner.output(
        compiler("CXX", "c++")?
            .args(&flags)
            .args(["-dM", "-E"])
            .arg(&source),
        "header ABI preprocessing",
    )?;
    let abi = abi_from_definitions(&definitions)?;
    ensure!(
        abi == installed.abi,
        "Header ABI mismatch\n  header: {}\n  pkg-config: {}\n  headers: {abi}\n  installed: {}",
        path.display(),
        pc_path.display(),
        installed.abi
    );

    let environment = Environment {
        values: BUILD_ENV
            .iter()
            .filter_map(|name| {
                env::var(name)
                    .ok()
                    .map(|value| ((*name).to_string(), value))
            })
            .collect(),
        cxx_version: runner.output(
            compiler("CXX", "c++")?.arg("--version"),
            "C++ compiler version",
        )?,
        cc_version: runner.output(compiler("CC", "cc")?.arg("--version"), "C compiler version")?,
        cflags: cflags.clone(),
    };
    let key = state::fingerprint(&(
        &environment,
        &abi,
        &dependencies,
        &pc_path,
        state::digest(&pc_bytes),
    ))?;
    Ok(Headers { path, abi, key })
}

fn abi_from_definitions(definitions: &str) -> Result<String> {
    let definitions: BTreeMap<_, _> = definitions
        .lines()
        .filter_map(|line| line.strip_prefix("#define ")?.split_once(' '))
        .collect();
    let value = |name: &str| -> Result<String> {
        let definition = definitions
            .get(name)
            .with_context(|| format!("Missing header macro {name}"))?;
        serde_json::from_str(definition.trim())
            .with_context(|| format!("Header macro {name} is not a string"))
    };
    // PluginAPI.hpp also defines compositor globals and cannot be linked as a standalone
    // probe. Match its __hyprland_api_get_client_hash formula using preprocessed macros.
    // A changed upstream formula fails the comparison with Hyprland's reported ABI.
    let mut abi = value("GIT_COMMIT_HASH")?;
    for (suffix, name) in [
        ("aq", "AQUAMARINE_VERSION"),
        ("hu", "HYPRUTILS_VERSION"),
        ("hg", "HYPRGRAPHICS_VERSION"),
        ("hc", "HYPRCURSOR_VERSION"),
        ("hlg", "HYPRLANG_VERSION"),
    ] {
        let version = value(name)?;
        let version = version
            .rsplit_once('.')
            .map_or(version.as_str(), |(base, _)| base);
        abi.push_str(&format!("_{suffix}_{version}"));
    }
    Ok(abi)
}

impl Headers {
    pub fn unchanged(&self, runner: &Runner) -> Result<()> {
        let current = check(runner, &Version::installed(runner)?)
            .context("Build environment changed; run update again")?;
        ensure!(
            current.key == self.key,
            "Build environment changed during the build; run update again"
        );
        Ok(())
    }
}
