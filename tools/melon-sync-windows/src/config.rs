use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct SaveSyncState {
    pub last_snapshot_id: Option<Uuid>,
    pub last_local_digest: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub email: Option<String>,
    pub device_key: String,
    pub device_id: Option<Uuid>,
    pub ryujinx_exe: Option<PathBuf>,
    pub save_directory: Option<PathBuf>,
    pub data_directory: Option<PathBuf>,
    pub title_id: String,
    pub save_data_id: String,
    pub profile_id: String,
    pub last_snapshot_id: Option<Uuid>,
    pub last_local_digest: Option<String>,
    pub save_states: HashMap<String, SaveSyncState>,
    pub start_with_windows: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            email: None,
            device_key: Uuid::new_v4().to_string(),
            device_id: None,
            ryujinx_exe: None,
            save_directory: None,
            data_directory: None,
            title_id: String::new(),
            save_data_id: String::new(),
            profile_id: String::new(),
            last_snapshot_id: None,
            last_local_digest: None,
            save_states: HashMap::new(),
            start_with_windows: true,
        }
    }
}

impl AppConfig {
    fn path() -> Result<PathBuf> {
        let dirs = ProjectDirs::from("com", "MelonNX", "MelonSync")
            .context("Cannot locate Windows application data directory")?;
        fs::create_dir_all(dirs.config_dir())?;
        Ok(dirs.config_dir().join("config.json"))
    }

    pub fn load() -> Result<Self> {
        let path = Self::path()?;
        if !path.exists() { return Ok(Self::default()); }
        let mut config: Self = serde_json::from_slice(&fs::read(path)?)?;
        // Migrate the former single-save baseline into the per-game/profile map.
        if config.save_states.is_empty()
            && (config.last_snapshot_id.is_some() || config.last_local_digest.is_some())
            && !config.title_id.is_empty()
            && !config.save_data_id.is_empty()
            && !config.profile_id.is_empty()
        {
            let key = format!(
                "{}:{}:{}",
                config.title_id.to_uppercase(),
                config.save_data_id.to_lowercase(),
                config.profile_id
            );
            config.save_states.insert(key, SaveSyncState {
                last_snapshot_id: config.last_snapshot_id,
                last_local_digest: config.last_local_digest.clone(),
            });
        }
        Ok(config)
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path()?;
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, serde_json::to_vec_pretty(self)?)?;
        if path.exists() { fs::remove_file(&path)?; }
        fs::rename(temp, path)?;
        Ok(())
    }
}

#[cfg(windows)]
pub fn set_auto_start(enabled: bool) -> Result<()> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu.create_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Run")?;
    let name = "MelonSync";
    if enabled {
        let exe = std::env::current_exe()?;
        key.set_value(name, &format!("\"{}\" --background", exe.display()))?;
    } else {
        let _ = key.delete_value(name);
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn set_auto_start(_enabled: bool) -> Result<()> {
    anyhow::bail!("Windows auto-start is only available on Windows")
}
