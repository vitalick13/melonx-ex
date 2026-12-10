use crate::auth::{self, Session, SUPABASE_PUBLISHABLE_KEY, SUPABASE_URL};
use crate::config::{AppConfig, SaveSyncState};
use anyhow::{bail, Context, Result};
use chrono::Utc;
use reqwest::blocking::{Body, Client, Response};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Sender;
use std::time::Duration;
use uuid::Uuid;
use walkdir::WalkDir;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
struct FileRecord {
    path: String,
    size: u64,
    sha256: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Manifest {
    id: Uuid,
    #[serde(rename = "schemaVersion")]
    schema_version: u32,
    #[serde(rename = "titleID")]
    title_id: String,
    #[serde(rename = "saveDataID")]
    save_data_id: String,
    #[serde(rename = "userID")]
    user_id: String,
    #[serde(rename = "deviceID")]
    device_id: String,
    #[serde(rename = "createdAt")]
    created_at: String,
    #[serde(rename = "parentSnapshotID")]
    parent_snapshot_id: Option<Uuid>,
    files: Vec<FileRecord>,
}

impl Manifest {
    fn local_digest(&self) -> String {
        let mut files = self.files.clone();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let inventory = files.iter()
            .map(|f| format!("{}\0{}\0{}", f.path, f.size, f.sha256))
            .collect::<Vec<_>>().join("\0");
        sha256_bytes(inventory.as_bytes())
    }
}

struct ProgressReader<R> {
    inner: R,
    read: u64,
    total: u64,
    label: &'static str,
    tx: Sender<super::WorkerEvent>,
}

impl<R: Read> Read for ProgressReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let count = self.inner.read(buffer)?;
        self.read += count as u64;
        if count > 0 && self.total > 0 {
            let _ = self.tx.send(super::WorkerEvent::Progress {
                label: self.label.into(),
                fraction: self.read as f32 / self.total as f32,
            });
        }
        Ok(count)
    }
}

fn http() -> Result<Client> {
    Ok(Client::builder().timeout(Duration::from_secs(300)).build()?)
}

fn api_post(session: &Session, body: Value) -> Result<Value> {
    let response = http()?.post(format!("{SUPABASE_URL}/functions/v1/save-sync"))
        .header("apikey", SUPABASE_PUBLISHABLE_KEY)
        .bearer_auth(&session.access_token)
        .json(&body)
        .send()?;
    parse_response(response)
}

fn parse_response(response: Response) -> Result<Value> {
    let status = response.status();
    let value: Value = response.json().unwrap_or_else(|_| json!({"error":"invalid_server_response"}));
    if !status.is_success() {
        bail!("Облачный сервер вернул HTTP {}: {}", status.as_u16(),
            value.get("error").and_then(Value::as_str).unwrap_or("ошибка запроса"));
    }
    Ok(value)
}

fn ensure_device(config: &mut AppConfig, session: &Session) -> Result<Uuid> {
    if let Some(id) = config.device_id { return Ok(id); }
    let response = api_post(session, json!({
        "action": "register_device",
        "device_key": config.device_key,
        "platform": "windows",
        "device_name": std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows PC".into())
    }))?;
    let id = response["device"]["id"].as_str()
        .context("Server response did not include device id")?.parse::<Uuid>()?;
    config.device_id = Some(id);
    config.save()?;
    Ok(id)
}

fn validate_config(config: &AppConfig) -> Result<(PathBuf, PathBuf)> {
    let exe = config.ryujinx_exe.clone().context("Укажите путь к Ryujinx.exe")?;
    let save = config.save_directory.clone().context("Укажите папку сохранения одной игры")?;
    if !exe.is_file() { bail!("Ryujinx.exe не найден: {}", exe.display()); }
    if !save.is_dir() { bail!("Папка сохранения не найдена: {}", save.display()); }
    if config.title_id.len() != 16 || !config.title_id.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("Title ID должен содержать 16 шестнадцатеричных символов");
    }
    if config.save_data_id.len() != 16 || !config.save_data_id.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("SaveDataId должен содержать 16 шестнадцатеричных символов");
    }
    if config.profile_id.trim().is_empty() { bail!("Укажите Profile ID"); }
    Ok((exe, save))
}

fn inventory(root: &Path) -> Result<Vec<FileRecord>> {
    let mut records = Vec::new();
    let mut total = 0u64;
    for entry in WalkDir::new(root).follow_links(false) {
        let entry = entry?;
        let meta = fs::symlink_metadata(entry.path())?;
        if meta.file_type().is_symlink() { bail!("Сохранение содержит символическую ссылку: {}", entry.path().display()); }
        if !meta.is_file() { continue; }
        let relative = entry.path().strip_prefix(root)?;
        let path = relative.components().map(|component| match component {
            Component::Normal(value) => value.to_string_lossy().to_string(),
            _ => String::new(),
        }).collect::<Vec<_>>().join("/");
        if path.is_empty() || path.starts_with('/') || path.split('/').any(|p| p.is_empty() || p == "." || p == "..") {
            bail!("Небезопасный путь в сохранении: {path}");
        }
        total = total.checked_add(meta.len()).context("Save size overflow")?;
        if total > MAX_ARCHIVE_BYTES { bail!("Папка сохранения превышает 512 MiB"); }
        records.push(FileRecord { path, size: meta.len(), sha256: sha256_file(entry.path())? });
    }
    records.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(records)
}

fn build_manifest(config: &AppConfig, session: &Session, device_id: Uuid, snapshot_id: Uuid,
                  parent: Option<Uuid>, root: &Path) -> Result<Manifest> {
    Ok(Manifest {
        id: snapshot_id,
        schema_version: 1,
        title_id: config.title_id.to_uppercase(),
        save_data_id: config.save_data_id.to_lowercase(),
        user_id: config.profile_id.clone(),
        device_id: device_id.to_string(),
        created_at: Utc::now().to_rfc3339(),
        parent_snapshot_id: parent,
        files: inventory(root)?,
    })
}

fn create_archive(root: &Path, destination: &Path, manifest: &Manifest) -> Result<(u64, String)> {
    if destination.exists() { fs::remove_file(destination)?; }
    let file = File::create(destination)?;
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for record in &manifest.files {
        let source = root.join(record.path.replace('/', std::path::MAIN_SEPARATOR_STR));
        zip.start_file(&record.path, options)?;
        let mut input = File::open(source)?;
        std::io::copy(&mut input, &mut zip)?;
    }
    zip.finish()?;
    let size = fs::metadata(destination)?.len();
    if size > MAX_ARCHIVE_BYTES { bail!("ZIP-архив превышает лимит 512 MiB"); }
    Ok((size, sha256_file(destination)?))
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 1024 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 { break; }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn sha256_bytes(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn get_head(session: &Session, config: &AppConfig) -> Result<Option<Value>> {
    let response = api_post(session, json!({
        "action": "get_head",
        "title_id": config.title_id.to_uppercase(),
        "save_data_id": config.save_data_id.to_lowercase(),
        "profile_id": config.profile_id
    }))?;
    Ok(if response["head"].is_null() { None } else { Some(response["head"].clone()) })
}

fn download_archive(session: &Session, owner_id: &str, snapshot: &Value, destination: &Path,
                    tx: &Sender<super::WorkerEvent>) -> Result<()> {
    let snapshot_id = snapshot["id"].as_str().context("Snapshot ID missing")?;
    let expected_size = snapshot["byte_size"].as_u64().context("Snapshot byte size missing")?;
    let expected_hash = snapshot["archive_sha256"].as_str().context("Snapshot SHA-256 missing")?;
    if expected_size > MAX_ARCHIVE_BYTES || expected_hash.len() != 64 { bail!("Invalid cloud archive metadata"); }
    let object = format!("{owner_id}/{snapshot_id}.zip");
    let url = format!("{SUPABASE_URL}/storage/v1/object/authenticated/melonx-save-snapshots/{object}");
    let mut response = http()?.get(url)
        .header("apikey", SUPABASE_PUBLISHABLE_KEY)
        .bearer_auth(&session.access_token).send()?;
    if !response.status().is_success() { bail!("Не удалось скачать архив: HTTP {}", response.status()); }
    let temp = destination.with_extension("download");
    let mut output = File::create(&temp)?;
    let mut downloaded = 0u64;
    let mut buffer = [0u8; 256 * 1024];
    loop {
        let count = response.read(&mut buffer)?;
        if count == 0 { break; }
        downloaded += count as u64;
        if downloaded > expected_size || downloaded > MAX_ARCHIVE_BYTES { bail!("Архив больше заявленного размера"); }
        output.write_all(&buffer[..count])?;
        let _ = tx.send(super::WorkerEvent::Progress {
            label: "Скачивание сохранения".into(),
            fraction: downloaded as f32 / expected_size.max(1) as f32,
        });
    }
    output.sync_all()?;
    if downloaded != expected_size || sha256_file(&temp)? != expected_hash {
        let _ = fs::remove_file(&temp);
        bail!("Размер или SHA-256 скачанного архива не совпадает");
    }
    fs::rename(temp, destination)?;
    Ok(())
}

fn safe_relative(path: &str) -> Result<PathBuf> {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') || path.contains('\0') || path.contains(':') {
        bail!("Unsafe ZIP path");
    }
    let result = Path::new(path);
    for component in result.components() {
        if !matches!(component, Component::Normal(_)) { bail!("Unsafe ZIP path: {path}"); }
    }
    Ok(result.to_path_buf())
}

fn restore_archive(archive_path: &Path, save_root: &Path, manifest_value: &Value, config: &AppConfig) -> Result<()> {
    let manifest: Manifest = serde_json::from_value(manifest_value.clone())?;
    if manifest.schema_version != 1 { bail!("Unsupported save manifest version"); }
    if manifest.title_id != config.title_id.to_uppercase()
        || manifest.save_data_id != config.save_data_id.to_lowercase()
        || manifest.user_id != config.profile_id {
        bail!("Cloud manifest belongs to a different game, save, or profile");
    }
    let staging = save_root.with_extension(format!("staging-{}", Uuid::new_v4()));
    let backup = save_root.with_extension(format!("backup-{}", Uuid::new_v4()));
    fs::create_dir_all(&staging)?;
    let expected = manifest.files.iter().map(|f| (f.path.clone(), f)).collect::<std::collections::HashMap<_,_>>();
    if expected.len() != manifest.files.len() { bail!("Manifest contains duplicate file paths"); }
    let mut seen = std::collections::HashSet::new();
    let result = (|| -> Result<()> {
        let file = File::open(archive_path)?;
        let mut archive = ZipArchive::new(file)?;
        let mut total = 0u64;
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index)?;
            if entry.is_dir() { continue; }
            if entry.unix_mode().map(|mode| (mode & 0o170000) == 0o120000).unwrap_or(false) {
                bail!("ZIP contains a symbolic link");
            }
            let name = entry.name().to_string();
            let relative = safe_relative(&name)?;
            if !seen.insert(name.clone()) { bail!("Duplicate ZIP entry: {name}"); }
            let record = expected.get(&name).context("ZIP contains a file not in the manifest")?;
            if entry.size() != record.size { bail!("Size mismatch: {name}"); }
            total += entry.size();
            if total > MAX_ARCHIVE_BYTES { bail!("Unpacked save exceeds 512 MiB"); }
            let target = staging.join(relative);
            if !target.starts_with(&staging) { bail!("ZIP path escapes staging directory"); }
            if let Some(parent) = target.parent() { fs::create_dir_all(parent)?; }
            let mut output = File::create(&target)?;
            std::io::copy(&mut entry, &mut output)?;
            if sha256_file(&target)? != record.sha256 { bail!("SHA-256 mismatch: {name}"); }
        }
        if seen.len() != expected.len() { bail!("ZIP is missing manifest files"); }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }

    if save_root.exists() { fs::rename(save_root, &backup).context("Cannot move current save to backup")?; }
    if let Err(error) = fs::rename(&staging, save_root) {
        if backup.exists() { let _ = fs::rename(&backup, save_root); }
        let _ = fs::remove_dir_all(&staging);
        return Err(error.into());
    }
    Ok(())
}

fn save_state_key(config: &AppConfig) -> String {
    format!(
        "{}:{}:{}",
        config.title_id.to_uppercase(),
        config.save_data_id.to_lowercase(),
        config.profile_id
    )
}

fn pull_if_needed(config: &mut AppConfig, session: &Session, owner_id: &str, tx: &Sender<super::WorkerEvent>) -> Result<Option<Uuid>> {
    let state_key = save_state_key(config);
    let sync_state = config.save_states.get(&state_key).cloned().unwrap_or_default();
    let save_root = config.save_directory.as_ref().context("Save folder missing")?;
    let current = inventory(save_root)?;
    let snapshot = match get_head(session, config)? {
        Some(head) if !head["snapshot"].is_null() => head["snapshot"].clone(),
        Some(_) | None => {
            let _ = tx.send(super::WorkerEvent::Status("В облаке пока нет сохранения; будет отправлена локальная версия после выхода".into()));
            return Ok(None);
        }
    };
    let remote_id = snapshot["id"].as_str().context("Cloud snapshot ID missing")?.parse::<Uuid>()?;
    if sync_state.last_snapshot_id == Some(remote_id) { return Ok(Some(remote_id)); }

    let current_manifest = Manifest {
        id: Uuid::nil(), schema_version: 1, title_id: config.title_id.clone(),
        save_data_id: config.save_data_id.clone(), user_id: config.profile_id.clone(),
        device_id: String::new(), created_at: String::new(), parent_snapshot_id: None, files: current,
    };
    let local_digest = current_manifest.local_digest();
    let local_is_empty = current_manifest.files.is_empty();
    let local_is_uninitialized = sync_state.last_local_digest.is_none() && local_is_empty;
    let local_is_known_clean = sync_state.last_local_digest.as_deref() == Some(local_digest.as_str());
    if !local_is_uninitialized && !local_is_known_clean {
        bail!("Конфликт: локальное сохранение изменено, а в облаке появилась другая версия. Ничего не перезаписано.");
    }

    let _ = tx.send(super::WorkerEvent::Status("Скачиваем новую облачную версию…".into()));
    let archive_path = std::env::temp_dir().join(format!("melon-sync-{}.zip", Uuid::new_v4()));
    download_archive(session, owner_id, &snapshot, &archive_path, tx)?;
    let restore_result = restore_archive(&archive_path, save_root, &snapshot["manifest"], config);
    let _ = fs::remove_file(&archive_path);
    restore_result?;
    let restored = inventory(save_root)?;
    let restored_manifest = Manifest { files: restored, ..current_manifest };
    let restored_digest = restored_manifest.local_digest();
    config.save_states.insert(state_key, SaveSyncState {
        last_snapshot_id: Some(remote_id),
        last_local_digest: Some(restored_digest.clone()),
    });
    config.last_local_digest = Some(restored_digest);
    config.last_snapshot_id = Some(remote_id);
    config.save()?;
    let _ = tx.send(super::WorkerEvent::Status("Облачное сохранение восстановлено".into()));
    Ok(Some(remote_id))
}

fn preserve_failed_archive(path: &Path, snapshot_id: Uuid) -> Result<PathBuf> {
    let dirs = directories::ProjectDirs::from("com", "MelonNX", "MelonSync")
        .context("Cannot locate Melon Sync data directory")?;
    let conflict_dir = dirs.data_local_dir().join("conflicts");
    fs::create_dir_all(&conflict_dir)?;
    let preserved = conflict_dir.join(format!("snapshot-{snapshot_id}.zip"));
    fs::rename(path, &preserved)?;
    Ok(preserved)
}

fn push_after_exit(config: &mut AppConfig, session: &Session, device_id: Uuid,
                   owner_id: &str, parent: Option<Uuid>, tx: &Sender<super::WorkerEvent>) -> Result<()> {
    let save_root = config.save_directory.as_ref().context("Save folder missing")?;
    let snapshot_id = Uuid::new_v4();
    let manifest = build_manifest(config, session, device_id, snapshot_id, parent, save_root)?;
    let archive_path = std::env::temp_dir().join(format!("melon-sync-{snapshot_id}.zip"));
    let (byte_size, archive_sha256) = create_archive(save_root, &archive_path, &manifest)?;
    let _ = tx.send(super::WorkerEvent::Progress { label: "Подготовка архива".into(), fraction: 1.0 });

    let publish_result = (|| -> Result<()> {
        let file = File::open(&archive_path)?;
        let reader = ProgressReader { inner: file, read: 0, total: byte_size, label: "Загрузка в облако", tx: tx.clone() };
        let object_path = format!("{SUPABASE_URL}/storage/v1/object/melonx-save-snapshots/{owner_id}/{snapshot_id}.zip");
        let response = http()?.post(object_path)
            .header("apikey", SUPABASE_PUBLISHABLE_KEY)
            .bearer_auth(&session.access_token)
            .header("x-upsert", "false")
            .header("content-type", "application/zip")
            .body(Body::new(reader)).send()?;
        if !response.status().is_success() {
            bail!("Ошибка загрузки архива: HTTP {}", response.status());
        }

        api_post(session, json!({
            "action": "commit_snapshot",
            "device_id": device_id,
            "snapshot_id": snapshot_id,
            "title_id": config.title_id.to_uppercase(),
            "save_data_id": config.save_data_id.to_lowercase(),
            "profile_id": config.profile_id,
            "parent_snapshot_id": parent,
            "archive_sha256": archive_sha256,
            "manifest": manifest,
            "byte_size": byte_size
        }))?;
        Ok(())
    })();

    if let Err(error) = publish_result {
        let preserved = preserve_failed_archive(&archive_path, snapshot_id)
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| archive_path.display().to_string());
        bail!("{error}. Локальная копия снимка сохранена: {preserved}");
    }
    let _ = fs::remove_file(&archive_path);
    let state_key = save_state_key(config);
    let local_digest = manifest.local_digest();
    config.save_states.insert(state_key, SaveSyncState {
        last_snapshot_id: Some(snapshot_id),
        last_local_digest: Some(local_digest.clone()),
    });
    config.last_snapshot_id = Some(snapshot_id);
    config.last_local_digest = Some(local_digest);
    config.save()?;
    let _ = tx.send(super::WorkerEvent::Progress { label: "Загрузка завершена".into(), fraction: 1.0 });
    Ok(())
}

pub fn launch_with_sync(config: &AppConfig, tx: &Sender<super::WorkerEvent>) -> Result<String> {
    let (exe, _save) = validate_config(config)?;
    let mut config = AppConfig::load()?;
    let session = auth::current_session()?;
    let device_id = ensure_device(&mut config, &session)?;
    let owner_id = session.user.id.clone();

    // Never pull or replace a save while the emulator is running. Check this
    // before any cloud operation that could restore files into the save root.
    #[cfg(windows)]
    {
        let output = Command::new("tasklist").args(["/FI", "IMAGENAME eq Ryujinx.exe", "/NH"]).output()?;
        let running = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase().contains("ryujinx.exe");
        if running {
            bail!("Ryujinx уже запущен. Закройте его и запускайте через Melon Sync, чтобы синхронизация завершилась до открытия сохранения.");
        }
    }

    let _ = tx.send(super::WorkerEvent::Status("Проверяем облачное сохранение".into()));
    let parent_snapshot_id = pull_if_needed(&mut config, &session, &owner_id, tx)?;

    let _ = tx.send(super::WorkerEvent::Status("Запускаем Ryujinx".into()));
    let mut command = Command::new(&exe);
    if let Some(parent) = exe.parent() { command.current_dir(parent); }
    let mut child = command.spawn().context("Не удалось запустить Ryujinx")?;
    let _ = child.wait().context("Ошибка ожидания завершения Ryujinx")?;

    let _ = tx.send(super::WorkerEvent::Status("Ryujinx закрыт. Обновляем сессию и создаём снимок".into()));
    let refreshed_session = auth::current_session()?;
    let refreshed_owner_id = refreshed_session.user.id.clone();
    if refreshed_owner_id != owner_id { bail!("Supabase account changed during the game session"); }
    push_after_exit(&mut config, &refreshed_session, device_id, &refreshed_owner_id, parent_snapshot_id, tx)?;
    Ok("Синхронизация завершена".into())
}
