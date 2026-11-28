use std::{collections::BTreeMap, fs, path::Path};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub repositories: BTreeMap<String, Repository>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Repository {
    pub url: String,
    pub plugins: Vec<String>,
    pub rev: Option<String>,
}

impl Config {
    pub fn read(path: &Path) -> Result<Self> {
        let input = fs::read_to_string(path).with_context(|| {
            format!(
                "Cannot read {}; see the example configuration",
                path.display()
            )
        })?;
        let config: Self = toml::from_str(&input).context("Invalid configuration")?;
        let mut names = BTreeMap::new();
        for (alias, repo) in &config.repositories {
            ensure!(!alias.is_empty(), "Repository aliases must not be empty");
            ensure!(
                !repo.url.trim().is_empty(),
                "Repository {alias} has an empty URL"
            );
            if let Some(rev) = &repo.rev {
                ensure!(
                    !rev.trim().is_empty(),
                    "Repository {alias} has an empty rev"
                );
            }
            for plugin in &repo.plugins {
                ensure!(
                    !plugin.is_empty(),
                    "Repository {alias} has an empty plugin name"
                );
                if let Some(previous) = names.insert(plugin, alias) {
                    anyhow::bail!(
                        "Plugin {plugin} is selected more than once ({previous}, {alias})"
                    );
                }
            }
        }
        Ok(config)
    }
}
