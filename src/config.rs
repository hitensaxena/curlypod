use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Config {
    #[serde(default)]
    pub pi_key: String,
    #[serde(default)]
    pub pi_secret: String,
    /// Optional curlyos-core base URL for listening-history ingest (e.g. http://localhost:8643).
    #[serde(default)]
    pub curlyos_url: String,
    /// Color theme name (see theme.rs).
    #[serde(default)]
    pub theme: String,
    /// Startup volume percent (0 = default 100).
    #[serde(default)]
    pub default_volume: f64,
    /// Whether skip-silence starts enabled.
    #[serde(default)]
    pub skip_silence_default: bool,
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
    // CURLYPOD_CONFIG_DIR overrides the location (used by self-tests).
    if let Ok(dir) = std::env::var("CURLYPOD_CONFIG_DIR") {
        return PathBuf::from(dir).join("config.json");
    }
    dirs().config_dir().join("config.json")
}

/// Persist config to disk (used by the in-app API-key setup).
pub fn save(cfg: &Config) -> std::io::Result<()> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(cfg).unwrap_or_default();
    std::fs::write(&path, json)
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
