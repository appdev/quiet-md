//! Quiet 本地文件夹 ↔ 轻羽 `vault-v2/` 双向同步引擎（互通 Markdown 与图片）：
//! - 自动导入 `.qingyu/library.json` 中的原生 folderId / noteId 映射，避免重复生成 UUID 与平铺到根目录
//! - 严格保留子文件夹层级与 `Trash/`（`trashed: true`）目录结构
//! - 写盘前做内容哈希对比，避免无效磁盘写入触发 FSEvents 刷新风暴
//! - 支持基于 `manifest.json.enc` ETag 的轻量 304 快路径检查

use super::{
    crypto::{
        parse_key_envelope, random_bytes, sha256_hex, unwrap_v2_key, wrap_v2_key, KeyEnvelope,
        SyncKey, KEY_FILE_PATH, REMOTE_MANIFEST_KEY,
    },
    protocol::{
        compare_files, load_remote_bytes, load_remote_text, publish_manifest, read_manifest,
        three_way_merge, upload_remote_bytes, Entry, Head,
    },
    s3::{GetResult, ObjectStore},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_ASSET_BYTES: usize = 64 * 1024 * 1024;
const CHECKPOINT_REL: &str = ".quiet/qingyu-sync.json";
const QINGYU_INDEX_REL: &str = ".qingyu/library.json";
const DEFAULT_FOLDER_ID: &str = "default";
const TRASH_DIR: &str = "Trash";

pub use super::model::{KeyState, SyncReport};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderMeta {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteMeta {
    pub id: String,
    pub folder_id: String,
    pub created_at: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict_of: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trashed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checkpoint {
    pub version: u8,
    pub repository: String,
    pub device_id: String,
    pub vault_id: Option<String>,
    pub baseline: Option<Head>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_manifest_etag: Option<String>,
    /// 轻羽 note_id -> 本地相对路径（如 `Android/a.md`、`Trash/b.md` 或 `a.md`）
    #[serde(default)]
    pub note_paths: BTreeMap<String, String>,
    /// 轻羽 folder_id -> 本地相对目录路径（根目录为 `""`）
    #[serde(default)]
    pub folder_paths: BTreeMap<String, String>,
    /// 保留轻羽原元数据，避免回写时丢字段
    #[serde(default)]
    pub note_metas: BTreeMap<String, NoteMeta>,
    #[serde(default)]
    pub folders: BTreeMap<String, FolderMeta>,
}

#[derive(Deserialize)]
struct NativeQingYuIndex {
    library: NativeQingYuLibrary,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeQingYuLibrary {
    #[serde(default)]
    folders: Vec<FolderMeta>,
    #[serde(default)]
    notes: Vec<NativeQingYuNote>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeQingYuNote {
    id: String,
    folder_id: String,
    #[serde(default)]
    created_at: f64,
    #[serde(default)]
    conflict_of: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    trashed: bool,
    #[serde(default)]
    path: String,
    #[serde(default)]
    filename: Option<String>,
}

impl Checkpoint {
    pub fn load(folder: &Path, repository: &str) -> Self {
        if let Ok(p) = checked_path(folder, CHECKPOINT_REL)
            && let Ok(bytes) = fs::read(p)
            && let Ok(cp) = serde_json::from_slice::<Self>(&bytes)
            && cp.repository == repository
        {
            return cp;
        }
        Self::fresh(folder, repository)
    }

    fn fresh(folder: &Path, repository: &str) -> Self {
        let mut cp = Self {
            version: 2,
            repository: repository.to_string(),
            device_id: uuid::Uuid::new_v4().to_string(),
            vault_id: None,
            baseline: None,
            last_manifest_etag: None,
            note_paths: BTreeMap::new(),
            folder_paths: BTreeMap::new(),
            note_metas: BTreeMap::new(),
            folders: BTreeMap::new(),
        };
        cp.seed_from_native_qingyu_index(folder);
        cp
    }

    /// 若目录本身是轻羽原生笔记库（含 `.qingyu/library.json`），预导入所有原生 folderId / noteId 映射，
    /// 避免首次同步给本地已有文件分配新 UUID 导致全量重复下载。
    fn seed_from_native_qingyu_index(&mut self, folder: &Path) {
        let Ok(idx_path) = checked_path(folder, QINGYU_INDEX_REL) else { return };
        let Ok(bytes) = fs::read(&idx_path) else { return };
        let Ok(parsed) = serde_json::from_slice::<NativeQingYuIndex>(&bytes) else { return };

        for f in parsed.library.folders {
            let dir_rel = resolve_folder_dir(&f);
            self.folder_paths.insert(f.id.clone(), dir_rel);
            self.folders.insert(f.id.clone(), f);
        }
        for n in parsed.library.notes {
            let rel = n.path.trim_start_matches('/').replace('\\', "/");
            if vault_path(&rel) && checked_path(folder, &rel).is_ok_and(|p| p.is_file()) {
                self.note_paths.insert(n.id.clone(), rel);
            }
            self.note_metas.insert(
                n.id.clone(),
                NoteMeta {
                    id: n.id,
                    folder_id: n.folder_id,
                    created_at: n.created_at,
                    conflict_of: n.conflict_of,
                    title: n.title,
                    pinned: Some(n.pinned),
                    trashed: Some(n.trashed),
                    filename: n.filename,
                    extra: BTreeMap::new(),
                },
            );
        }
    }

    pub fn save(&self, folder: &Path) -> Result<(), String> {
        let p = checked_path(folder, CHECKPOINT_REL)?;
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建同步目录失败：{e}"))?;
        }
        let json = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        crate::store::write_atomic(&p, &json).map_err(|e| format!("保存同步状态失败：{e}"))
    }
}

// ---------- 轻羽虚拟路径编码（与 MiaoYanEditor 100% 一致） ----------

pub fn encode_id(id: &str) -> String {
    URL_SAFE_NO_PAD.encode(id.as_bytes())
}

pub fn decode_id(b64: &str) -> Option<String> {
    let bytes = URL_SAFE_NO_PAD.decode(b64.as_bytes()).ok()?;
    String::from_utf8(bytes).ok()
}

pub fn note_path(id: &str) -> String {
    format!("notes/{}.md", encode_id(id))
}

pub fn meta_path(id: &str) -> String {
    format!("library/notes/{}.json", encode_id(id))
}

pub fn folder_path(id: &str) -> String {
    format!("library/folders/{}.json", encode_id(id))
}

pub fn asset_path(rel: &str) -> String {
    format!("assets/{}.bin", encode_id(rel))
}

pub fn parse_note_id(vpath: &str) -> Option<String> {
    vpath
        .strip_prefix("notes/")
        .and_then(|s| s.strip_suffix(".md"))
        .and_then(decode_id)
}

pub fn parse_meta_id(vpath: &str) -> Option<String> {
    vpath
        .strip_prefix("library/notes/")
        .and_then(|s| s.strip_suffix(".json"))
        .and_then(decode_id)
}

pub fn parse_folder_id(vpath: &str) -> Option<String> {
    vpath
        .strip_prefix("library/folders/")
        .and_then(|s| s.strip_suffix(".json"))
        .and_then(decode_id)
}

pub fn parse_asset_rel(vpath: &str) -> Option<String> {
    let rel = vpath
        .strip_prefix("assets/")
        .and_then(|s| s.strip_suffix(".bin"))
        .and_then(decode_id)?;
    (vault_path(&rel) && is_image_ext(&rel)).then_some(rel)
}

fn vault_path(rel: &str) -> bool {
    crate::remote::safe_path(rel)
        && rel.split('/').all(|part| !part.starts_with('.') || matches!(part, ".assets" | ".attachments"))
}

fn checked_path(root: &Path, rel: &str) -> Result<std::path::PathBuf, String> {
    if !crate::remote::safe_path(rel) { return Err("轻羽同步路径无效".into()) }
    let mut path = root.to_path_buf();
    for part in rel.split('/') {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(meta) if !meta.is_dir() && !meta.is_file() => return Err("轻羽同步不能访问符号链接或特殊文件".into()),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("检查轻羽同步路径失败：{e}")),
        }
    }
    Ok(path)
}

// ---------- 密钥检查与解锁 ----------

pub fn check_key_state<S: ObjectStore + ?Sized>(store: &S) -> Result<KeyState, String> {
    key_status(store).map(|(state, _)| state)
}

/// Inspect the current envelope and identify the key a local cache may unlock.
pub fn key_status<S: ObjectStore + ?Sized>(store: &S) -> Result<(KeyState, Option<String>), String> {
    match store.get_if_changed(KEY_FILE_PATH, None)? {
        GetResult::Absent | GetResult::Unchanged => {
            if store.get(REMOTE_MANIFEST_KEY)?.is_some() {
                Ok((KeyState::MissingKey, None))
            } else {
                Ok((KeyState::New, None))
            }
        }
        GetResult::Found { body, .. } => match parse_key_envelope(&body)? {
            KeyEnvelope::V1Bucket { .. } => Ok((KeyState::V1Ready, None)),
            KeyEnvelope::V2Password { key_id, .. } => Ok((KeyState::Locked, Some(key_id))),
        },
    }
}

pub fn unlock_with_password<S: ObjectStore + ?Sized>(store: &S, password: &str) -> Result<SyncKey, String> {
    unlock(store, password, true)
}

pub const LEGACY_PASSWORDLESS: &str = "该同步库使用旧密钥格式，请使用新的同步前缀";

pub fn unlock_password_protected<S: ObjectStore + ?Sized>(store: &S, password: &str) -> Result<SyncKey, String> {
    if password.trim().is_empty() { return Err("请输入数据仓库密钥".into()); }
    unlock(store, password, false)
}

fn unlock<S: ObjectStore + ?Sized>(store: &S, password: &str, allow_legacy: bool) -> Result<SyncKey, String> {
    match store.get_if_changed(KEY_FILE_PATH, None)? {
        GetResult::Absent | GetResult::Unchanged => {
            if store.get(REMOTE_MANIFEST_KEY)?.is_some() {
                return Err("远端同步密钥缺失，已停止以保护已有笔记".into());
            }
            let raw = random_bytes::<32>()?;
            let wrapped = wrap_v2_key(&raw, store.repository(), password)?;
            let created = store.put_if_absent(KEY_FILE_PATH, wrapped)?;
            if !created {
                let bytes = store.get(KEY_FILE_PATH)?.ok_or("无法读取远端同步密钥")?;
                return unlock_envelope(&bytes, store.repository(), password, allow_legacy);
            }
            SyncKey::from_raw(raw)
        }
        GetResult::Found { body, .. } => unlock_envelope(&body, store.repository(), password, allow_legacy),
    }
}

fn unlock_envelope(bytes: &[u8], repository: &str, password: &str, allow_legacy: bool) -> Result<SyncKey, String> {
    match parse_key_envelope(bytes)? {
        KeyEnvelope::V1Bucket { raw } if allow_legacy => SyncKey::from_raw(raw),
        KeyEnvelope::V1Bucket { .. } => Err(LEGACY_PASSWORDLESS.into()),
        KeyEnvelope::V2Password { key_id, salt, nonce, wrapped, normalization } => {
            let raw = unwrap_v2_key(
                &key_id,
                &salt,
                &nonce,
                &wrapped,
                normalization.as_deref(),
                repository,
                password,
            )?;
            SyncKey::from_raw(raw)
        }
    }
}

// ---------- 本地文件夹扫描 ----------

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as f64
}

fn file_mtime_ms(path: &Path) -> f64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as f64)
        .unwrap_or_else(now_ms)
}

fn is_image_ext(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg", ".avif", ".heic", ".bmp", ".ico"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

fn sanitize_filename(name: &str) -> String {
    let trimmed = name.trim();
    let clean: String = trimmed
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let clean = clean.trim_matches('.').trim().to_string();
    if clean.is_empty() {
        "未命名笔记".to_string()
    } else {
        clean
    }
}

fn resolve_folder_dir(fmeta: &FolderMeta) -> String {
    let p = fmeta.path.trim().trim_matches('/').replace('\\', "/");
    if vault_path(&p) {
        return p;
    }
    if fmeta.id == DEFAULT_FOLDER_ID {
        return String::new();
    }
    sanitize_filename(&fmeta.name)
}

/// 仅当目标文件不存在或内容哈希不一致时写入，避免无效写盘触发 FSEvents 风暴。
fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<bool, String> {
    if let Ok(existing) = fs::read(path)
        && existing == bytes
    {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    crate::store::write_atomic(path, bytes).map_err(|e| format!("写入文件 {} 失败：{e}", path.display()))?;
    Ok(true)
}

struct ScannedLocal {
    files: BTreeMap<String, (Entry, Vec<u8>)>,
    /// 本地已存在的 `.md` 内容哈希 -> 相对路径（用于首次对齐避免重复落盘）
    md_by_hash: HashMap<String, String>,
    skipped_non_md: usize,
}

fn walk_local_dir(
    root: &Path,
    dir: &Path,
    md_files: &mut Vec<String>,
    asset_files: &mut Vec<String>,
    dirs: &mut Vec<String>,
    skipped: &mut usize,
) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("读取目录失败：{e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("读取目录条目失败：{e}"))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name == ".DS_Store"
            || name == "Thumbs.db"
            || name == ".git"
            || name == ".quiet"
            || name == ".qingyu"
            || name == ".miaoyan"
            || name == ".miaoyan-conflicts"
            || name == ".qingyu-conflicts"
        {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .ok()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        if name.starts_with('.') && !matches!(name.as_str(), ".assets" | ".attachments") { continue }
        let ty = entry.file_type().map_err(|e| format!("读取文件类型失败：{e}"))?;
        if !vault_path(&rel) || ty.is_symlink() { return Err("文件夹中有轻羽同步无法安全访问的路径".into()) }
        if ty.is_dir() {
            if name == "thumbs" && rel.starts_with(".assets/") {
                continue;
            }
            if name == ".assets" || name == ".attachments" {
                walk_assets(root, &path, asset_files)?;
            } else if !name.starts_with('.') {
                if rel != TRASH_DIR {
                    dirs.push(rel);
                }
                walk_local_dir(root, &path, md_files, asset_files, dirs, skipped)?;
            }
        } else if ty.is_file() {
            if name.to_ascii_lowercase().ends_with(".md") {
                md_files.push(rel);
            } else if is_image_ext(&name) {
                asset_files.push(rel);
            } else if !name.starts_with('.') {
                *skipped += 1;
            }
        }
    }
    Ok(())
}

fn walk_assets(root: &Path, dir: &Path, asset_files: &mut Vec<String>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("读取资源目录失败：{e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("读取资源条目失败：{e}"))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name == ".DS_Store" || name == "thumbs" {
            continue;
        }
        let ty = entry.file_type().map_err(|e| format!("读取资源类型失败：{e}"))?;
        if ty.is_symlink() { return Err("轻羽同步不能访问资源目录中的符号链接".into()) }
        if ty.is_dir() {
            walk_assets(root, &path, asset_files)?;
        } else if ty.is_file() && is_image_ext(&name) && let Ok(rel) = path.strip_prefix(root) {
            let rel = rel.to_string_lossy().replace('\\', "/");
            if !vault_path(&rel) { return Err("图片使用了轻羽同步不支持的路径".into()) }
            asset_files.push(rel);
        }
    }
    Ok(())
}

fn scan_local(root: &Path, cp: &mut Checkpoint) -> Result<ScannedLocal, String> {
    let mut md_files = Vec::new();
    let mut asset_files = Vec::new();
    let mut dirs = Vec::new();
    let mut skipped_non_md = 0usize;
    walk_local_dir(root, root, &mut md_files, &mut asset_files, &mut dirs, &mut skipped_non_md)?;
    md_files.sort();
    asset_files.sort();
    dirs.sort();

    let mut dir_to_folder: HashMap<String, String> = cp
        .folder_paths
        .iter()
        .map(|(id, p)| (p.clone(), id.clone()))
        .collect();

    let has_root_md = md_files.iter().any(|r| !r.contains('/'));
    if has_root_md && !dir_to_folder.contains_key("") {
        let fid = cp
            .folders
            .values()
            .find(|f| f.id == DEFAULT_FOLDER_ID || f.path.is_empty())
            .map(|f| f.id.clone())
            .unwrap_or_else(|| DEFAULT_FOLDER_ID.to_string());
        dir_to_folder.insert(String::new(), fid.clone());
        cp.folder_paths.insert(fid.clone(), String::new());
        cp.folders.entry(fid.clone()).or_insert_with(|| FolderMeta {
            id: fid,
            name: "备忘录".into(),
            path: String::new(),
            extra: BTreeMap::new(),
        });
    }

    let mut active_folder_ids = HashSet::new();
    if let Some(root_fid) = dir_to_folder.get("") {
        active_folder_ids.insert(root_fid.clone());
    }
    for d in &dirs {
        let fid = if let Some(existing) = dir_to_folder.get(d) {
            existing.clone()
        } else {
            let new_id = uuid::Uuid::new_v4().to_string();
            let name = d.rsplit('/').next().unwrap_or(d).to_string();
            dir_to_folder.insert(d.clone(), new_id.clone());
            cp.folder_paths.insert(new_id.clone(), d.clone());
            cp.folders.insert(
                new_id.clone(),
                FolderMeta { id: new_id.clone(), name, path: d.clone(), extra: BTreeMap::new() },
            );
            new_id
        };
        active_folder_ids.insert(fid);
    }

    let mut path_to_note: HashMap<String, String> = cp
        .note_paths
        .iter()
        .map(|(id, p)| (p.clone(), id.clone()))
        .collect();

    let mut files = BTreeMap::<String, (Entry, Vec<u8>)>::new();
    let mut md_by_hash = HashMap::<String, String>::new();

    // 1. 文件夹元数据
    for fid in &active_folder_ids {
        if let Some(fmeta) = cp.folders.get(fid) {
            let bytes = serde_json::to_vec(fmeta).map_err(|e| e.to_string())?;
            let entry = Entry {
                hash: sha256_hex(&bytes),
                size: bytes.len() as u64,
                mtime: now_ms(),
                kind: "file".into(),
                extra: BTreeMap::new(),
            };
            files.insert(folder_path(fid), (entry, bytes));
        }
    }

    // 2. Markdown 笔记与元数据
    let mut active_note_ids = HashSet::new();
    for rel in &md_files {
        let full = root.join(rel);
        let bytes = fs::read(&full).map_err(|e| format!("读取笔记 {rel} 失败：{e}"))?;
        let hash = sha256_hex(&bytes);
        md_by_hash.entry(hash.clone()).or_insert_with(|| rel.clone());

        let mtime = file_mtime_ms(&full);
        let in_trash = rel.starts_with(&format!("{TRASH_DIR}/"));
        let (dir_rel, fname) = rel.rsplit_once('/').unwrap_or(("", rel.as_str()));
        let title_stem = fname.strip_suffix(".md").unwrap_or(fname).to_string();

        let nid = if let Some(existing) = path_to_note.get(rel) {
            existing.clone()
        } else {
            let new_id = uuid::Uuid::new_v4().to_string();
            path_to_note.insert(rel.clone(), new_id.clone());
            cp.note_paths.insert(new_id.clone(), rel.clone());
            new_id
        };
        active_note_ids.insert(nid.clone());

        let folder_id = if in_trash {
            cp.note_metas
                .get(&nid)
                .map(|m| m.folder_id.clone())
                .unwrap_or_else(|| DEFAULT_FOLDER_ID.to_string())
        } else {
            dir_to_folder
                .get(dir_rel)
                .cloned()
                .unwrap_or_else(|| DEFAULT_FOLDER_ID.to_string())
        };

        let meta = cp.note_metas.entry(nid.clone()).or_insert_with(|| NoteMeta {
            id: nid.clone(),
            folder_id: folder_id.clone(),
            created_at: mtime,
            conflict_of: None,
            title: Some(title_stem.clone()),
            pinned: Some(false),
            trashed: Some(in_trash),
            filename: Some(fname.to_string()),
            extra: BTreeMap::new(),
        });
        meta.folder_id = folder_id;
        meta.title = Some(title_stem);
        meta.filename = Some(fname.to_string());
        meta.trashed = Some(in_trash);

        let note_entry = Entry {
            hash,
            size: bytes.len() as u64,
            mtime,
            kind: "file".into(),
            extra: BTreeMap::new(),
        };
        files.insert(note_path(&nid), (note_entry, bytes));

        let meta_bytes = serde_json::to_vec(meta).map_err(|e| e.to_string())?;
        let meta_entry = Entry {
            hash: sha256_hex(&meta_bytes),
            size: meta_bytes.len() as u64,
            mtime,
            kind: "file".into(),
            extra: BTreeMap::new(),
        };
        files.insert(meta_path(&nid), (meta_entry, meta_bytes));
    }

    cp.note_paths.retain(|id, _| active_note_ids.contains(id));

    // 3. 图片附件
    for rel in &asset_files {
        let full = root.join(rel);
        let bytes = fs::read(&full).map_err(|e| format!("读取图片 {rel} 失败：{e}"))?;
        if bytes.len() > MAX_ASSET_BYTES {
            continue;
        }
        let mtime = file_mtime_ms(&full);
        let entry = Entry {
            hash: sha256_hex(&bytes),
            size: bytes.len() as u64,
            mtime,
            kind: "file".into(),
            extra: BTreeMap::new(),
        };
        files.insert(asset_path(rel), (entry, bytes));
    }

    Ok(ScannedLocal { files, md_by_hash, skipped_non_md })
}

// ---------- 完整双向同步 ----------

fn target_md_rel_path(cp: &Checkpoint, meta: &NoteMeta) -> String {
    let base_name = meta
        .filename
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            let s = s.strip_suffix(".md").unwrap_or(s);
            format!("{}.md", sanitize_filename(s))
        })
        .unwrap_or_else(|| {
            let t = meta.title.as_deref().unwrap_or("未命名笔记");
            format!("{}.md", sanitize_filename(t))
        });

    if meta.trashed == Some(true) {
        return format!("{TRASH_DIR}/{base_name}");
    }

    let dir = cp
        .folder_paths
        .get(&meta.folder_id)
        .cloned()
        .or_else(|| cp.folders.get(&meta.folder_id).map(resolve_folder_dir))
        .filter(|p| vault_path(p))
        .unwrap_or_default();

    if dir.is_empty() {
        base_name
    } else {
        format!("{dir}/{base_name}")
    }
}

fn download_note_path(folder: &Path, cp: &Checkpoint, id: &str) -> Result<String, String> {
    if let Some(rel) = cp.note_paths.get(id) { return Ok(rel.clone()) }
    let name = cp.note_metas.get(id).map(|m| target_md_rel_path(cp, m))
        .unwrap_or_else(|| format!("{}.md", sanitize_filename(id)));
    let stem = name.strip_suffix(".md").unwrap_or(&name);
    for rel in std::iter::once(name.clone()).chain((2..).map(|n| format!("{stem} ({n}).md"))) {
        if !cp.note_paths.values().any(|p| p.eq_ignore_ascii_case(&rel))
            && !checked_path(folder, &rel)?.try_exists().map_err(|e| e.to_string())? {
            return Ok(rel);
        }
    }
    unreachable!()
}

/// 轻量 ETag 检查：远端清单未变（HTTP 304）返回 `Ok(false)`，有变化或无缓存返回 `Ok(true)`。
pub fn remote_manifest_changed<S: ObjectStore>(folder: &Path, store: &S) -> Result<bool, String> {
    let cp = Checkpoint::load(folder, store.repository());
    let Some(ref etag) = cp.last_manifest_etag else {
        return Ok(true);
    };
    match store.get_if_changed(REMOTE_MANIFEST_KEY, Some(etag))? {
        GetResult::Unchanged => Ok(false),
        GetResult::Absent | GetResult::Found { .. } => Ok(true),
    }
}

/// 在给定本地文件夹与轻羽 `vault-v2/` 远端之间执行一次完整双向同步。
pub fn sync_folder<S: ObjectStore + ?Sized>(
    folder: &Path,
    store: &S,
    key: &SyncKey,
) -> Result<SyncReport, String> {
    fs::create_dir_all(folder).map_err(|e| format!("无法访问同步文件夹：{e}"))?;

    for attempt in 0..3 {
        let remote_pair = read_manifest(store, key)?;
        let (remote_head, remote_etag) = match remote_pair {
            Some((h, etag)) => (Some(h), etag),
            None => (None, None),
        };
        let mut cp = Checkpoint::load(folder, store.repository());
        // Two S3 buckets can share a prefix. A different vault has no common baseline.
        if cp.vault_id.as_ref().is_some_and(|id| remote_head.as_ref().is_none_or(|head| &head.vault_id != id)) {
            cp = Checkpoint::fresh(folder, store.repository());
        }
        let scanned = scan_local(folder, &mut cp)?;
        let local_entries: BTreeMap<String, Entry> = scanned.files.iter().map(|(k, (e, _))| (k.clone(), e.clone())).collect();

        let diff = compare_files(cp.baseline.as_ref(), &local_entries, remote_head.as_ref());
        let mut report = SyncReport { skipped_non_md: scanned.skipped_non_md, ..Default::default() };

        let mut next_files: BTreeMap<String, Entry> = remote_head
            .as_ref()
            .map(|h| h.files.clone())
            .unwrap_or_default();
        let mut to_upload: BTreeMap<String, (Entry, Vec<u8>, bool)> = BTreeMap::new();
        // 先收集待写入磁盘的文件，集中落盘，减少 FSEvents 触发次数
        let mut pending_writes: Vec<(String, Vec<u8>)> = Vec::new();

        if let Some(ref rh) = remote_head {
            // 1. 先补全远端所有缺失或变化的文件夹元数据，保证后续笔记路径能正确归入对应子目录
            for (vpath, entry) in &rh.files {
                let Some(fid) = parse_folder_id(vpath) else { continue };
                let changed = diff.remote_changes.contains(vpath) || !cp.folders.contains_key(&fid);
                if changed
                    && let Some(bytes) = load_remote_bytes(store, key, &entry.hash, Some(entry.size))?
                    && let Ok(fmeta) = serde_json::from_slice::<FolderMeta>(&bytes)
                {
                    let dir_rel = resolve_folder_dir(&fmeta);
                    if !dir_rel.is_empty() {
                        fs::create_dir_all(checked_path(folder, &dir_rel)?).map_err(|e| e.to_string())?;
                    }
                    cp.folder_paths.insert(fid.clone(), dir_rel);
                    cp.folders.insert(fid, fmeta);
                }
            }
            for vpath in &diff.remote_changes {
                if let Some(fid) = parse_folder_id(vpath) && !rh.files.contains_key(vpath) {
                    cp.folders.remove(&fid);
                    cp.folder_paths.remove(&fid);
                }
            }

            // 2. 补全远端所有缺失或变化的笔记元数据
            for (vpath, entry) in &rh.files {
                let Some(nid) = parse_meta_id(vpath) else { continue };
                let changed = diff.remote_changes.contains(vpath) || !cp.note_metas.contains_key(&nid);
                if changed
                    && let Some(bytes) = load_remote_bytes(store, key, &entry.hash, Some(entry.size))?
                    && let Ok(nmeta) = serde_json::from_slice::<NoteMeta>(&bytes)
                {
                    cp.note_metas.insert(nid, nmeta);
                }
            }
            for vpath in &diff.remote_changes {
                if let Some(nid) = parse_meta_id(vpath) && !rh.files.contains_key(vpath) {
                    cp.note_metas.remove(&nid);
                }
            }

            // 3. 处理远端笔记正文和图片附件变化
            for vpath in &diff.remote_changes {
                if let Some(nid) = parse_note_id(vpath) {
                    if let Some(entry) = rh.files.get(vpath) {
                        // 若本地已有内容哈希完全一致的同文件（例如首次对接已有轻羽目录），直接复用映射不重复落盘
                        if !cp.note_paths.contains_key(&nid)
                            && let Some(existing_rel) = scanned.md_by_hash.get(&entry.hash)
                        {
                            cp.note_paths.insert(nid, existing_rel.clone());
                            continue;
                        }
                        if let Some(bytes) = load_remote_bytes(store, key, &entry.hash, Some(entry.size))? {
                            let target_rel = download_note_path(folder, &cp, &nid)?;
                            cp.note_paths.insert(nid, target_rel.clone());
                            pending_writes.push((target_rel, bytes));
                        }
                    } else if let Some(old_rel) = cp.note_paths.remove(&nid)
                        && vault_path(&old_rel) && old_rel.to_ascii_lowercase().ends_with(".md")
                    {
                        report.deleted_local += usize::from(remove_if_present(&checked_path(folder, &old_rel)?)?);
                    }
                } else if let Some(asset_rel) = parse_asset_rel(vpath) {
                    if let Some(entry) = rh.files.get(vpath) {
                        if let Some(bytes) = load_remote_bytes(store, key, &entry.hash, Some(entry.size))? {
                            pending_writes.push((asset_rel, bytes));
                        }
                    } else {
                        report.deleted_local += usize::from(remove_if_present(&checked_path(folder, &asset_rel)?)?);
                    }
                }
            }
        }

        // 4. 处理本地变化（准备上传或从远端清单移除）
        for vpath in &diff.local_changes {
            if let Some((entry, bytes)) = scanned.files.get(vpath) {
                let allow_chunk = vpath.starts_with("assets/");
                to_upload.insert(vpath.clone(), (entry.clone(), bytes.clone(), allow_chunk));
                next_files.insert(vpath.clone(), entry.clone());
            } else {
                next_files.remove(vpath);
            }
        }

        // 5. 处理双向冲突
        for conflict in &diff.conflicts {
            let vpath = &conflict.path;
            if let Some(nid) = parse_note_id(vpath) {
                let local_bytes = scanned.files.get(vpath).map(|(_, b)| b.clone());
                let remote_bytes = match &conflict.remote_hash {
                    Some(h) => load_remote_bytes(store, key, h, None)?,
                    None => None,
                };
                let base_text = match &conflict.baseline_hash {
                    Some(h) => load_remote_text(store, key, h)?,
                    None => None,
                };
                match (local_bytes, remote_bytes) {
                    (Some(lb), Some(rb)) => {
                        let ltxt = String::from_utf8_lossy(&lb);
                        let rtxt = String::from_utf8_lossy(&rb);
                        if let Some(merged) = base_text
                            .as_deref()
                            .and_then(|b| three_way_merge(b, &ltxt, &rtxt))
                        {
                            let mbytes = merged.into_bytes();
                            if let Some(rel) = cp.note_paths.get(&nid) {
                                pending_writes.push((rel.clone(), mbytes.clone()));
                            }
                            let entry = Entry {
                                hash: sha256_hex(&mbytes),
                                size: mbytes.len() as u64,
                                mtime: now_ms(),
                                kind: "file".into(),
                                extra: BTreeMap::new(),
                            };
                            to_upload.insert(vpath.clone(), (entry.clone(), mbytes, false));
                            next_files.insert(vpath.clone(), entry);
                        } else {
                            let rel = download_note_path(folder, &cp, &nid)?;
                            let stem = rel.strip_suffix(".md").unwrap_or(&rel);
                            let short = &sha256_hex(&rb)[..8];
                            let conflict_rel = format!("{stem}（冲突-{short}）.md");
                            pending_writes.push((conflict_rel, rb));
                            report.conflicts += 1;
                        }
                    }
                    (Some(lb), None) => {
                        let entry = Entry {
                            hash: sha256_hex(&lb),
                            size: lb.len() as u64,
                            mtime: now_ms(),
                            kind: "file".into(),
                            extra: BTreeMap::new(),
                        };
                        to_upload.insert(vpath.clone(), (entry.clone(), lb, false));
                        next_files.insert(vpath.clone(), entry);
                    }
                    (None, Some(rb)) => {
                        let rel = download_note_path(folder, &cp, &nid)?;
                        cp.note_paths.insert(nid, rel.clone());
                        pending_writes.push((rel, rb));
                    }
                    (None, None) => {}
                }
            } else if let Some(asset_rel) = parse_asset_rel(vpath)
                && let Some(h) = &conflict.remote_hash
                && let Some(rb) = load_remote_bytes(store, key, h, None)?
            {
                let (prefix, ext) = asset_rel
                    .rsplit_once('.')
                    .map(|(a, b)| (a, format!(".{b}")))
                    .unwrap_or((asset_rel.as_str(), String::new()));
                let copy = format!("{prefix}（冲突-{}）{ext}", &h[..8.min(h.len())]);
                pending_writes.push((copy, rb));
                report.conflicts += 1;
            }
        }

        // 6. 集中落盘（内容未变则跳过写盘，避免触发多余 FSEvents）
        for (rel, bytes) in pending_writes {
            if !vault_path(&rel) || !(rel.to_ascii_lowercase().ends_with(".md") || is_image_ext(&rel)) {
                return Err("轻羽同步文件路径无效".into());
            }
            if write_if_changed(&checked_path(folder, &rel)?, &bytes)? {
                report.downloaded += 1;
            }
        }

        // 7. 决定是否需要发布新清单
        let needs_publish = !to_upload.is_empty()
            || remote_head.as_ref().is_none_or(|rh| rh.files != next_files);

        if needs_publish {
            for (entry, bytes, allow_chunk) in to_upload.values() {
                upload_remote_bytes(store, key, &entry.hash, bytes, *allow_chunk)?;
                report.uploaded += 1;
            }
            let vault_id = remote_head
                .as_ref()
                .map(|h| h.vault_id.clone())
                .or_else(|| cp.vault_id.clone())
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            let new_head = Head {
                version: 3,
                vault_id: vault_id.clone(),
                snapshot_id: uuid::Uuid::new_v4().to_string(),
                parent_snapshot_id: remote_head.as_ref().map(|h| h.snapshot_id.clone()),
                device_id: cp.device_id.clone(),
                device_name: Some("Quiet.md".into()),
                created_at: now_ms(),
                files: next_files,
                folders: None,
                reset_generations: remote_head.as_ref().and_then(|h| h.reset_generations.clone()),
                authors: remote_head.as_ref().and_then(|h| h.authors.clone()),
            };
            let published = publish_manifest(store, key, &new_head, remote_etag.as_deref())?;
            if !published {
                if attempt < 2 {
                    continue;
                }
                return Err("云端清单同时被其他设备更新，请稍后重试同步".into());
            }
            cp.vault_id = Some(vault_id);
            cp.baseline = Some(new_head);
            // 发布后重新读取最新 ETag 供下次 304 快路径使用
            if let Ok(Some((_, new_etag))) = read_manifest(store, key) {
                cp.last_manifest_etag = new_etag;
            } else {
                cp.last_manifest_etag = None;
            }
        } else if let Some(rh) = remote_head {
            cp.vault_id = Some(rh.vault_id.clone());
            cp.baseline = Some(rh);
            cp.last_manifest_etag = remote_etag;
        }

        cp.save(folder)?;
        return Ok(report);
    }

    Err("同步重试次数已达上限".into())
}

fn remove_if_present(path: &Path) -> Result<bool, String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("删除轻羽同步文件失败：{e}")),
    }
}

/// 同步无法三路合并时写出的冲突副本（`{prefix}（冲突-{8hex}）{ext}`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictFile {
    pub conflict_rel: String,
    pub original_rel: String,
    pub original_exists: bool,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictAction {
    /// 保留本机原文件，删除冲突副本。
    KeepLocal,
    /// 用冲突副本覆盖原文件，并删除冲突副本。
    KeepRemote,
}

const CONFLICT_TAG_PREFIX: &str = "（冲突-";
const CONFLICT_TAG_SUFFIX: &str = "）";

/// 若 `rel` 是轻羽同步写出的冲突副本路径，返回其对应的原文件相对路径。
pub fn parse_conflict_original(rel: &str) -> Option<String> {
    let (dir, name) = match rel.rsplit_once('/') {
        Some((d, n)) => (Some(d), n),
        None => (None, rel),
    };
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, Some(e)),
        _ => (name, None),
    };
    let head = stem.strip_suffix(CONFLICT_TAG_SUFFIX)?;
    let (base, hash) = head.rsplit_once(CONFLICT_TAG_PREFIX)?;
    if base.is_empty() || hash.len() != 8 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let orig_name = match ext {
        Some(e) => format!("{base}.{e}"),
        None => base.to_string(),
    };
    Some(match dir {
        Some(d) => format!("{d}/{orig_name}"),
        None => orig_name,
    })
}

/// 扫描文件夹中尚未处理的冲突副本（跳过 `.quiet`、`.git` 等内部目录，保留 `.assets`）。
pub fn scan_conflicts(folder: &Path) -> Vec<ConflictFile> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<ConflictFile>) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if path.is_dir() {
                if name.starts_with('.') && name != ".assets" {
                    continue;
                }
                walk(root, &path, out);
            } else if path.is_file()
                && let Ok(rel) = path.strip_prefix(root)
            {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                if let Some(original_rel) = parse_conflict_original(&rel_str) {
                    let original_exists = root.join(&original_rel).is_file();
                    let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    out.push(ConflictFile { conflict_rel: rel_str, original_rel, original_exists, size });
                }
            }
        }
    }
    let mut out = Vec::new();
    if folder.is_dir() {
        walk(folder, folder, &mut out);
    }
    out.sort_by(|a, b| a.original_rel.cmp(&b.original_rel).then_with(|| a.conflict_rel.cmp(&b.conflict_rel)));
    out
}

/// 解决单个冲突副本：保留本机（删除副本）或用云端覆盖（原子替换原文件并删除副本）。
pub fn resolve_conflict(folder: &Path, conflict_rel: &str, action: ConflictAction) -> Result<String, String> {
    if conflict_rel.split('/').any(|p| p.is_empty() || p == "." || p == "..") {
        return Err("非法的冲突文件路径".into());
    }
    let original_rel = parse_conflict_original(conflict_rel).ok_or_else(|| "不是有效的冲突副本路径".to_string())?;
    let conflict_path = folder.join(conflict_rel);
    if !conflict_path.is_file() {
        return Err("冲突副本已不存在".into());
    }
    match action {
        ConflictAction::KeepLocal => {
            fs::remove_file(&conflict_path).map_err(|e| format!("删除冲突副本失败：{e}"))?;
        }
        ConflictAction::KeepRemote => {
            let bytes = fs::read(&conflict_path).map_err(|e| format!("读取冲突副本失败：{e}"))?;
            let orig_path = folder.join(&original_rel);
            if let Some(parent) = orig_path.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
            }
            let tmp = orig_path.with_extension("qy-resolve.tmp");
            fs::write(&tmp, &bytes).map_err(|e| format!("写入临时文件失败：{e}"))?;
            fs::rename(&tmp, &orig_path).map_err(|e| format!("替换原文件失败：{e}"))?;
            let _ = remove_if_present(&conflict_path)?;
        }
    }
    Ok(original_rel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::qingyu::s3::MemoryStore;

    #[test]
    fn first_sync_keeps_different_notes_with_the_same_name() {
        let store = MemoryStore::new("same-name");
        let key = SyncKey::from_raw([7; 32]).unwrap();
        let root = std::env::temp_dir().join(format!("qingyu-sync-test-{}", uuid::Uuid::new_v4()));
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("日记.md"), "来自轻羽").unwrap();
        fs::write(b.join("日记.md"), "来自 Web").unwrap();
        sync_folder(&a, &store, &key).unwrap();
        sync_folder(&b, &store, &key).unwrap();
        assert_eq!(fs::read_to_string(b.join("日记.md")).unwrap(), "来自 Web");
        assert_eq!(fs::read_to_string(b.join("日记 (2).md")).unwrap(), "来自轻羽");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sync_filters_internal_paths_and_requires_image_assets() {
        assert!(vault_path(".assets/image.webp"));
        assert!(!vault_path(".quiet-server/qingyu-session.json"));
        assert!(parse_asset_rel(&asset_path(".assets/image.webp")).is_some());
        assert!(parse_asset_rel(&asset_path("note.md")).is_none());
    }

    #[test]
    fn different_vault_with_the_same_prefix_cannot_delete_local_notes() {
        let (old, new) = (MemoryStore::new("shared-prefix"), MemoryStore::new("shared-prefix"));
        let (old_key, new_key) = (SyncKey::from_raw([1; 32]).unwrap(), SyncKey::from_raw([2; 32]).unwrap());
        let folder = std::env::temp_dir().join(format!("qingyu-sync-test-{}", uuid::Uuid::new_v4()));
        let note = folder.join("Kept.md");
        fs::create_dir_all(&folder).unwrap();
        fs::write(&note, "Keep this note").unwrap();
        sync_folder(&folder, &old, &old_key).unwrap();
        assert!(sync_folder(&folder, &new, &new_key).unwrap().uploaded > 0);
        assert_eq!(fs::read_to_string(&note).unwrap(), "Keep this note");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn password_protected_vault_requires_a_key_and_preserves_existing_envelopes() {
        let store = MemoryStore::new("custom-prefix");
        assert!(unlock_password_protected(&store, " ").is_err());
        assert!(store.get(KEY_FILE_PATH).unwrap().is_none());
        let created = unlock_password_protected(&store, "test-vault-pass").unwrap();
        let envelope = store.get(KEY_FILE_PATH).unwrap().unwrap();
        assert_eq!(key_status(&store).unwrap(), (KeyState::Locked, Some(sha256_hex(created.raw()))));
        assert!(unlock_password_protected(&store, "wrong-pass").is_err());
        assert_eq!(unlock_password_protected(&store, "test-vault-pass").unwrap().raw(), created.raw());
        assert_eq!(store.get(KEY_FILE_PATH).unwrap().unwrap(), envelope);

        let legacy = serde_json::to_vec(&serde_json::json!({"version": 1, "protection": "bucket-permissions",
            "key": super::super::crypto::encode_cached_key(created.raw())})).unwrap();
        store.put(KEY_FILE_PATH, legacy.clone()).unwrap();
        assert_eq!(check_key_state(&store).unwrap(), KeyState::V1Ready);
        assert_eq!(unlock_password_protected(&store, "test-vault-pass").err().as_deref(), Some(LEGACY_PASSWORDLESS));
        assert_eq!(store.get(KEY_FILE_PATH).unwrap().unwrap(), legacy);
    }

    #[test]
    fn two_devices_sync_and_three_way_merge_markdown_and_images() {
        let store = MemoryStore::new("space-test-1");
        let key = unlock_with_password(&store, "test-vault-pass").unwrap();
        assert_eq!(check_key_state(&store).unwrap(), KeyState::Locked);

        let key_b = unlock_with_password(&store, "test-vault-pass").unwrap();
        assert_eq!(key.raw(), key_b.raw());

        let tmp = std::env::temp_dir().join(format!("qingyu-sync-test-{}", uuid::Uuid::new_v4()));
        let dir_a = tmp.join("device_a");
        let dir_b = tmp.join("device_b");
        fs::create_dir_all(dir_a.join("工作")).unwrap();
        fs::create_dir_all(dir_a.join("Trash")).unwrap();
        fs::create_dir_all(dir_a.join(".assets")).unwrap();
        fs::create_dir_all(&dir_b).unwrap();

        fs::write(dir_a.join("工作/周报.md"), "# 周报\n\n第一行\n第二行\n第三行\n").unwrap();
        fs::write(dir_a.join("Trash/旧草稿.md"), "旧草稿").unwrap();
        fs::write(dir_a.join(".assets/pic.png"), b"\x89PNG\r\n\x1a\nfake-png").unwrap();

        let r1 = sync_folder(&dir_a, &store, &key).unwrap();
        assert!(r1.uploaded >= 4);

        let r2 = sync_folder(&dir_b, &store, &key_b).unwrap();
        assert_eq!(r2.downloaded, 3);
        assert_eq!(
            fs::read_to_string(dir_b.join("工作/周报.md")).unwrap(),
            "# 周报\n\n第一行\n第二行\n第三行\n"
        );
        // 废纸篓笔记必须落在 Trash/ 下，而不是根目录
        assert!(dir_b.join("Trash/旧草稿.md").is_file());
        assert!(!dir_b.join("旧草稿.md").exists());
        assert!(!dir_b.join("周报.md").exists());
        assert_eq!(
            fs::read(dir_b.join(".assets/pic.png")).unwrap(),
            b"\x89PNG\r\n\x1a\nfake-png"
        );

        // 远端无变更时，ETag 快路径直接返回 false
        assert!(!remote_manifest_changed(&dir_b, &store).unwrap());

        fs::write(dir_a.join("工作/周报.md"), "# 周报（A改标题）\n\n第一行\n第二行\n第三行\n").unwrap();
        fs::write(dir_b.join("工作/周报.md"), "# 周报\n\n第一行\n第二行\n第三行（B改尾部）\n").unwrap();

        sync_folder(&dir_a, &store, &key).unwrap();
        sync_folder(&dir_b, &store, &key_b).unwrap();
        sync_folder(&dir_a, &store, &key).unwrap();

        let expected = "# 周报（A改标题）\n\n第一行\n第二行\n第三行（B改尾部）\n";
        assert_eq!(fs::read_to_string(dir_a.join("工作/周报.md")).unwrap(), expected);
        assert_eq!(fs::read_to_string(dir_b.join("工作/周报.md")).unwrap(), expected);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn conflict_files_parse_scan_and_resolve() {
        assert_eq!(parse_conflict_original("周报（冲突-1234abcd）.md").as_deref(), Some("周报.md"));
        assert_eq!(parse_conflict_original("工作/周报（冲突-deadbeef）.md").as_deref(), Some("工作/周报.md"));
        assert_eq!(parse_conflict_original(".assets/pic（冲突-00112233）.png").as_deref(), Some(".assets/pic.png"));
        assert_eq!(parse_conflict_original("普通笔记.md"), None);
        assert_eq!(parse_conflict_original("普通（冲突-nothex!）.md"), None);

        let tmp = std::env::temp_dir().join(format!("qingyu-conflict-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(tmp.join("工作")).unwrap();
        fs::write(tmp.join("工作/周报.md"), "local version").unwrap();
        fs::write(tmp.join("工作/周报（冲突-1234abcd）.md"), "remote version").unwrap();
        fs::write(tmp.join("工作/孤立（冲突-deadbeef）.md"), "orphan remote").unwrap();

        let found = scan_conflicts(&tmp);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].original_rel, "工作/周报.md");
        assert!(found[0].original_exists);
        assert_eq!(found[1].original_rel, "工作/孤立.md");
        assert!(!found[1].original_exists);

        // 用云端覆盖
        resolve_conflict(&tmp, "工作/周报（冲突-1234abcd）.md", ConflictAction::KeepRemote).unwrap();
        assert_eq!(fs::read_to_string(tmp.join("工作/周报.md")).unwrap(), "remote version");
        assert!(!tmp.join("工作/周报（冲突-1234abcd）.md").exists());

        // 保留本机（删除冲突副本）
        resolve_conflict(&tmp, "工作/孤立（冲突-deadbeef）.md", ConflictAction::KeepLocal).unwrap();
        assert!(!tmp.join("工作/孤立（冲突-deadbeef）.md").exists());
        assert!(scan_conflicts(&tmp).is_empty());

        let _ = fs::remove_dir_all(&tmp);
    }
}
