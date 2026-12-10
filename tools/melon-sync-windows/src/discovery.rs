use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

const INDEX_RELATIVE: &str = "bis/system/save/8000000000000000/0/imkvdb.arc";
const HEADER_SIZE: usize = 12;
const ENTRY_SIZE: usize = 0x8c;
const ACCOUNT_SAVE_TYPE: u8 = 1;
const DEVICE_SAVE_TYPE: u8 = 3;
const ZERO_PROFILE_ID: &str = "00000000000000000000000000000000";

#[derive(Clone, Debug)]
pub struct DiscoveredSave {
    pub key: String,
    pub title_id: String,
    pub save_data_id: String,
    pub profile_id: String,
    pub game_title: String,
    pub profile_name: String,
    pub save_path: PathBuf,
}

fn index_path(root: &Path) -> PathBuf {
    root.join(INDEX_RELATIVE)
}

fn committed_save_path(root: &Path, save_data_id: &str) -> PathBuf {
    root.join("bis").join("user").join("save")
        .join(save_data_id).join("0")
}

pub fn resolve_data_root(selected: &Path) -> Result<PathBuf> {
    let candidates = [selected.to_path_buf(), selected.join("portable")];
    for candidate in candidates {
        if index_path(&candidate).is_file() {
            return Ok(candidate);
        }
    }
    bail!(
        "Не найден индекс сохранений Ryujinx (bis/system/save/8000000000000000/0/imkvdb.arc). Выберите корневую папку данных Ryujinx или её portable-папку."
    )
}

fn read_profiles(root: &Path) -> HashMap<String, String> {
    let path = root.join("system").join("Profiles.json");
    let Ok(bytes) = fs::read(path) else { return HashMap::new() };
    let Ok(json) = serde_json::from_slice::<Value>(&bytes) else { return HashMap::new() };
    let profiles = json.get("profiles")
        .or_else(|| json.get("Profiles"))
        .and_then(Value::as_array);
    let mut result = HashMap::new();
    if let Some(profiles) = profiles {
        for profile in profiles {
            let id = profile.get("userId").or_else(|| profile.get("UserId")).and_then(Value::as_str);
            let name = profile.get("name").or_else(|| profile.get("Name")).and_then(Value::as_str);
            if let (Some(id), Some(name)) = (id, name) {
                result.insert(id.to_ascii_lowercase(), name.to_owned());
            }
        }
    }
    result
}

fn game_title(root: &Path, title_id: &str) -> String {
    let metadata_path = root.join("games").join(title_id.to_ascii_lowercase())
        .join("gui").join("metadata.json");
    let Ok(bytes) = fs::read(metadata_path) else { return title_id.to_owned() };
    let Ok(metadata) = serde_json::from_slice::<Value>(&bytes) else { return title_id.to_owned() };
    metadata.get("title").or_else(|| metadata.get("Title"))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(title_id)
        .to_owned()
}

fn read_u64_le(bytes: &[u8], offset: usize) -> Result<u64> {
    let slice = bytes.get(offset..offset + 8).context("Повреждённая запись imkvdb.arc")?;
    Ok(u64::from_le_bytes(slice.try_into()?))
}

fn is_supported_save_type(save_type: u8) -> bool {
    save_type == ACCOUNT_SAVE_TYPE || save_type == DEVICE_SAVE_TYPE
}

fn read_profile_id(entry: &[u8]) -> Result<String> {
    // Ryujinx UserId stores High then Low, each as a little-endian u64.
    let high = read_u64_le(entry, 0x14)?;
    let low = read_u64_le(entry, 0x1c)?;
    Ok(format!("{high:016x}{low:016x}"))
}

pub fn discover(selected: &Path) -> Result<(PathBuf, Vec<DiscoveredSave>)> {
    let root = resolve_data_root(selected)?;
    let index = fs::read(index_path(&root)).context("Не удалось прочитать imkvdb.arc")?;
    if index.len() < HEADER_SIZE || &index[..4] != b"IMKV"
        || (index.len() - HEADER_SIZE) % ENTRY_SIZE != 0 {
        bail!("Индекс imkvdb.arc имеет неизвестный или повреждённый формат");
    }

    let profiles = read_profiles(&root);
    let mut saves = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for entry in index[HEADER_SIZE..].chunks_exact(ENTRY_SIZE) {
        if &entry[..4] != b"IMEN" {
            bail!("В imkvdb.arc найдена повреждённая запись");
        }

        let save_type = *entry.get(0x2c).context("Повреждённая запись imkvdb.arc")?;
        // Account saves belong to a Switch profile. Device saves (used by some
        // titles, including Animal Crossing: New Horizons) have an all-zero UserId.
        if !is_supported_save_type(save_type) {
            continue;
        }

        let title_id = format!("{:016X}", read_u64_le(entry, 0x0c)?);
        let save_data_id = format!("{:016x}", read_u64_le(entry, 0x4c)?);
        let profile_id = if save_type == DEVICE_SAVE_TYPE {
            ZERO_PROFILE_ID.to_owned()
        } else {
            read_profile_id(entry)?
        };
        let key = format!("{title_id}:{save_data_id}:{profile_id}");
        if !seen.insert(key.clone()) {
            continue;
        }

        let save_path = committed_save_path(&root, &save_data_id);
        if !save_path.is_dir() {
            continue;
        }

        let profile_name = if save_type == DEVICE_SAVE_TYPE {
            "Устройство".to_owned()
        } else {
            profiles.get(&profile_id)
                .cloned()
                .unwrap_or_else(|| format!("Профиль {}", &profile_id[..8]))
        };
        saves.push(DiscoveredSave {
            key,
            game_title: game_title(&root, &title_id),
            title_id,
            save_data_id,
            profile_id,
            profile_name,
            save_path,
        });
    }

    saves.sort_by(|a, b| a.game_title.to_lowercase().cmp(&b.game_title.to_lowercase())
        .then(a.profile_name.to_lowercase().cmp(&b.profile_name.to_lowercase())));
    Ok((root, saves))
}

pub fn find_ryujinx_exe(data_root: &Path) -> Option<PathBuf> {
    let mut candidates = vec![
        data_root.join("Ryujinx.exe"),
        data_root.join("portable").join("Ryujinx.exe"),
    ];
    for variable in ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(base) = std::env::var_os(variable) {
            let base = PathBuf::from(base);
            candidates.push(base.join("Programs").join("Ryujinx").join("Ryujinx.exe"));
            candidates.push(base.join("Ryujinx").join("Ryujinx.exe"));
        }
    }
    for key in [
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\App Paths\Ryujinx.exe",
        r"HKLM\Software\Microsoft\Windows\CurrentVersion\App Paths\Ryujinx.exe",
        r"HKLM\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\App Paths\Ryujinx.exe",
    ] {
        if let Ok(output) = std::process::Command::new("reg.exe")
            .args(["query", key, "/ve"])
            .output()
        {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                if let Some((_, value)) = line.split_once("REG_SZ") {
                    candidates.push(PathBuf::from(value.trim().trim_matches('"')));
                }
            }
        }
    }
    if let Ok(output) = std::process::Command::new("where.exe").arg("Ryujinx.exe").output() {
        if output.status.success() {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                candidates.push(PathBuf::from(line.trim()));
            }
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn committed_save_path_uses_ryujinx_zero_directory() {
        let root = Path::new("C:/Ryujinx");
        assert_eq!(
            committed_save_path(root, "0000000000001234"),
            PathBuf::from("C:/Ryujinx/bis/user/save/0000000000001234/0")
        );
    }

    #[test]
    fn parses_save_entry_ids_and_profile() {
        let mut entry = vec![0u8; ENTRY_SIZE];
        entry[..4].copy_from_slice(b"IMEN");
        entry[0x0c..0x14].copy_from_slice(&0x0100_a3d0_08c5_c000u64.to_le_bytes());
        entry[0x14..0x1c].copy_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
        entry[0x1c..0x24].copy_from_slice(&0x99aa_bbcc_ddee_ff00u64.to_le_bytes());
        entry[0x2c] = ACCOUNT_SAVE_TYPE;
        entry[0x4c..0x54].copy_from_slice(&0x1234u64.to_le_bytes());

        assert_eq!(format!("{:016X}", read_u64_le(&entry, 0x0c).unwrap()), "0100A3D008C5C000");
        assert_eq!(read_profile_id(&entry).unwrap(), "112233445566778899aabbccddeeff00");
        assert_eq!(format!("{:016x}", read_u64_le(&entry, 0x4c).unwrap()), "0000000000001234");
    }

    #[test]
    fn account_and_device_save_types_are_supported() {
        assert!(is_supported_save_type(ACCOUNT_SAVE_TYPE));
        assert!(is_supported_save_type(DEVICE_SAVE_TYPE));
        assert!(!is_supported_save_type(0));
        assert!(!is_supported_save_type(2));
    }

    #[test]
    fn device_saves_use_zero_profile_identity() {
        let mut entry = vec![0u8; ENTRY_SIZE];
        entry[0x2c] = DEVICE_SAVE_TYPE;
        assert_eq!(read_profile_id(&entry).unwrap(), ZERO_PROFILE_ID);
    }
}
