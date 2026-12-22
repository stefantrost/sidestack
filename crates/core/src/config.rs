use std::path::{Path, PathBuf};
use std::{env, fs, io};

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Folder holding the group folders; a leading `~/` is the home folder.
    pub root: String,
    /// Folders under `root` whose direct children are projects.
    pub groups: Vec<String>,
    pub llm: Llm,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Llm {
    /// An OpenAI-compatible endpoint, up to and including `/v1`.
    pub base_url: String,
    pub model: String,
    /// Sent when set. Qwen in LM Studio answers in the wrong field unless this is `none`.
    pub reasoning_effort: Option<String>,
    /// Environment variable holding the API key.
    pub api_key_env: Option<String>,
    /// Project data only leaves this computer when this is true.
    pub allow_remote: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            root: "~/Projects".into(),
            groups: ["personal", "playground", "techscene"].map(String::from).into(),
            llm: Llm::default(),
        }
    }
}

impl Default for Llm {
    fn default() -> Llm {
        Llm {
            base_url: "http://localhost:1234/v1".into(),
            model: "qwen/qwen3.6-35b-a3b".into(),
            reasoning_effort: Some("none".into()),
            api_key_env: None,
            allow_remote: false,
        }
    }
}

impl Config {
    pub fn load(file: &Path) -> Result<Config> {
        let text = match fs::read_to_string(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Config::default()),
            text => text.with_context(|| format!("can't read {}", file.display()))?,
        };
        serde_json::from_str(&text).with_context(|| format!("{} is not valid", file.display()))
    }

    pub fn root(&self, home: &Path) -> PathBuf {
        match self.root.strip_prefix("~/") {
            Some(rest) => home.join(rest),
            None => PathBuf::from(&self.root),
        }
    }
}

pub fn config_file(home: &Path) -> PathBuf {
    env::var_os("SIDESTACK_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config/sidestack/config.json"))
}

pub fn data_dir(home: &Path) -> PathBuf {
    if let Some(dir) = env::var_os("SIDESTACK_DATA") {
        return PathBuf::from(dir);
    }
    if cfg!(target_os = "macos") {
        return home.join("Library/Application Support/sidestack");
    }
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"))
        .join("sidestack")
}
