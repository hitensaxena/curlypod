use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Config {
    #[serde(default)]
    pub pi_key: String,
    #[serde(default)]
    pub pi_secret: String,
}

impl Config {
    pub fn has_keys(&self) -> bool {
        !self.pi_key.trim().is_empty() && !self.pi_secret.trim().is_empty()
    }
}

pub fn dirs() -> ProjectDirs {
    ProjectDirs::from("dev", "curlypod", "curlypod")
        .expect("could not determine a home directory")
}

pub fn config_path() -> PathBuf {
    dirs().config_dir().join("config.json")
}

/// Load config, preferring environment variables over the on-disk file so the
/// app works in either style.
pub fn load() -> Config {
    let mut cfg: Config = std::fs::read_to_string(config_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    if let Ok(k) = std::env::var("CURLYPOD_PI_KEY") {
        if !k.is_empty() {
            cfg.pi_key = k;
        }
    }
    if let Ok(s) = std::env::var("CURLYPOD_PI_SECRET") {
        if !s.is_empty() {
            cfg.pi_secret = s;
        }
    }
    cfg
}
