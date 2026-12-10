//! 轻羽 mdsync 核心同步协议（同步版）：manifest CAS、加密对象/分块读写、三路差异比较与行级三路合并。

use super::{
    crypto::{fastcdc_chunks, sha256_hex, SyncKey, CHUNK_THRESHOLD, REMOTE_MANIFEST_KEY},
    s3::{GetResult, ObjectStore},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub hash: String,
    pub size: u64,
    pub mtime: f64,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

fn default_kind() -> String {
    "file".to_owned()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Head {
    pub version: u8,
    pub vault_id: String,
    pub snapshot_id: String,
    pub parent_snapshot_id: Option<String>,
    pub device_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    pub created_at: f64,
    pub files: BTreeMap<String, Entry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folders: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_generations: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authors: Option<serde_json::Value>,
}

#[derive(Debug, Default)]
pub struct Diff {
    pub local_changes: Vec<String>,
    pub remote_changes: Vec<String>,
    pub converged: Vec<String>,
    pub conflicts: Vec<Conflict>,
}

#[derive(Clone, Debug)]
pub struct Conflict {
    pub path: String,
    pub baseline_hash: Option<String>,
    pub local_hash: Option<String>,
    pub remote_hash: Option<String>,
}

/// 三路比较 baseline / local / remote。
pub fn compare_files(
    baseline: Option<&Head>,
    local: &BTreeMap<String, Entry>,
    remote: Option<&Head>,
) -> Diff {
    let mut all_paths = HashSet::<&str>::new();
    if let Some(b) = baseline {
        for k in b.files.keys() {
            all_paths.insert(k.as_str());
        }
    }
    for k in local.keys() {
        all_paths.insert(k.as_str());
    }
    if let Some(r) = remote {
        for k in r.files.keys() {
            all_paths.insert(k.as_str());
        }
    }

    let mut sorted: Vec<&str> = all_paths.into_iter().collect();
    sorted.sort_unstable();

    let mut diff = Diff::default();
    for path in sorted {
        let b = baseline.and_then(|h| h.files.get(path)).map(|e| e.hash.as_str());
        let l = local.get(path).map(|e| e.hash.as_str());
        let r = remote.and_then(|h| h.files.get(path)).map(|e| e.hash.as_str());

        if l == r {
            if b != r && remote.is_some() {
                diff.converged.push(path.to_owned());
            }
        } else if l == b {
            diff.remote_changes.push(path.to_owned());
        } else if r == b {
            diff.local_changes.push(path.to_owned());
        } else {
            diff.conflicts.push(Conflict {
                path: path.to_owned(),
                baseline_hash: b.map(ToOwned::to_owned),
                local_hash: l.map(ToOwned::to_owned),
                remote_hash: r.map(ToOwned::to_owned),
            });
        }
    }
    diff
}

// ---------- 远端对象 & 清单读写 ----------

pub fn read_manifest<S: ObjectStore + ?Sized>(
    store: &S,
    key: &SyncKey,
) -> Result<Option<(Head, Option<String>)>, String> {
    match store.get_if_changed(REMOTE_MANIFEST_KEY, None)? {
        GetResult::Absent | GetResult::Unchanged => Ok(None),
        GetResult::Found { body, etag } => {
            let plain = key.decrypt_blob(&body)?;
            let head: Head = serde_json::from_slice(&plain)
                .map_err(|_| "远端同步清单格式无效".to_owned())?;
            if head.version > 3 {
                return Err(format!("远端同步清单版本 {} 高于当前支持版本", head.version));
            }
            Ok(Some((head, etag)))
        }
    }
}

pub fn publish_manifest<S: ObjectStore + ?Sized>(
    store: &S,
    key: &SyncKey,
    head: &Head,
    expected_etag: Option<&str>,
) -> Result<bool, String> {
    let body = key.encrypt_manifest(head)?;
    store.put_if_match(REMOTE_MANIFEST_KEY, body, expected_etag)
}

pub fn load_remote_bytes<S: ObjectStore + ?Sized>(
    store: &S,
    key: &SyncKey,
    hash: &str,
    size_hint: Option<u64>,
) -> Result<Option<Vec<u8>>, String> {
    let obj_key = format!("objects/{hash}");
    let rec_key = format!("recipes/{hash}");
    let order = if size_hint.is_some_and(|s| s as usize >= CHUNK_THRESHOLD) {
        [rec_key.as_str(), obj_key.as_str()]
    } else {
        [obj_key.as_str(), rec_key.as_str()]
    };

    let mut found: Option<(&str, Vec<u8>)> = None;
    for candidate in order {
        if let Some(blob) = store.get(candidate)? {
            found = Some((candidate, blob));
            break;
        }
    }
    let Some((storage_key, blob)) = found else {
        return Ok(None);
    };

    let plain = if blob.first() == Some(&3) {
        let (header, payload) = key.decrypt_described(&blob)?;
        if let Some(chunks) = header.get("chunks").and_then(|v| v.as_array()) {
            if !payload.is_empty() {
                return Err("远端分块清单格式无效".into());
            }
            let mut assembled = Vec::with_capacity(size_hint.unwrap_or(0) as usize);
            for item in chunks {
                let arr = item.as_array().ok_or("远端分块条目无效")?;
                let cid = arr
                    .first()
                    .and_then(|v| v.as_str())
                    .ok_or("远端分块 ID 无效")?;
                let chunk_blob = store
                    .get(&format!("chunks/{cid}"))?
                    .ok_or_else(|| format!("远端分块缺失：{cid}"))?;
                let chunk_plain = key.decrypt_blob(&chunk_blob)?;
                assembled.extend_from_slice(&chunk_plain);
            }
            assembled
        } else {
            if storage_key.starts_with("recipes/") {
                return Err("远端分块清单缺少 chunks 字段".into());
            }
            payload
        }
    } else {
        if storage_key.starts_with("recipes/") {
            return Err("远端分块清单版本无效".into());
        }
        key.decrypt_blob(&blob)?
    };

    if sha256_hex(&plain) != hash {
        return Err(format!("远端对象哈希校验失败：{hash}"));
    }
    Ok(Some(plain))
}

pub fn load_remote_text<S: ObjectStore + ?Sized>(
    store: &S,
    key: &SyncKey,
    hash: &str,
) -> Result<Option<String>, String> {
    let Some(bytes) = load_remote_bytes(store, key, hash, None)? else {
        return Ok(None);
    };
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| "远端文本文件 UTF-8 编码无效".to_owned())
}

pub fn upload_remote_bytes<S: ObjectStore + ?Sized>(
    store: &S,
    key: &SyncKey,
    hash: &str,
    bytes: &[u8],
    allow_chunking: bool,
) -> Result<(), String> {
    let max_whole = store.max_whole_object_bytes();
    let should_chunk = allow_chunking && bytes.len() >= CHUNK_THRESHOLD;
    if should_chunk {
        return upload_chunked(store, key, hash, bytes);
    }
    let encrypted = key.encrypt_object(bytes)?;
    if max_whole.is_some_and(|limit| encrypted.len() > limit) {
        if allow_chunking {
            return upload_chunked(store, key, hash, bytes);
        }
        return Err("无法将加密对象分片至云存储大小限制".into());
    }
    store.put(&format!("objects/{hash}"), encrypted)
}

fn upload_chunked<S: ObjectStore + ?Sized>(
    store: &S,
    key: &SyncKey,
    hash: &str,
    bytes: &[u8],
) -> Result<(), String> {
    let chunks = fastcdc_chunks(bytes);
    let mut manifest_chunks = Vec::with_capacity(chunks.len());
    let mut uploaded = HashSet::new();
    for chunk in chunks {
        let cid = key.chunk_id(chunk);
        manifest_chunks.push(serde_json::json!([cid, chunk.len()]));
        if uploaded.insert(cid.clone()) {
            let chunk_key = format!("chunks/{cid}");
            if !store.exists(&chunk_key)? {
                let enc = key.encrypt_object(chunk)?;
                store.put(&chunk_key, enc)?;
            }
        }
    }
    let header = serde_json::json!({ "chunks": manifest_chunks });
    let recipe_blob = key.encrypt_described(&header, &[])?;
    store.put(&format!("recipes/{hash}"), recipe_blob)
}

// ---------- 三路行级无冲突合并 ----------

fn split_lines_keep_ending(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            lines.push(&text[start..=i]);
            start = i + 1;
        }
        i += 1;
    }
    if start < bytes.len() {
        lines.push(&text[start..]);
    }
    lines
}

#[derive(Debug, Clone)]
struct EditHunk {
    base_start: usize,
    base_end: usize,
    replacement: Vec<String>,
}

fn diff_lines(base: &[&str], target: &[&str]) -> Option<Vec<EditHunk>> {
    let mut prefix = 0usize;
    while prefix < base.len() && prefix < target.len() && base[prefix] == target[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < base.len() - prefix
        && suffix < target.len() - prefix
        && base[base.len() - 1 - suffix] == target[target.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let b_mid = &base[prefix..base.len() - suffix];
    let t_mid = &target[prefix..target.len() - suffix];
    if b_mid.is_empty() && t_mid.is_empty() {
        return Some(Vec::new());
    }
    if b_mid.len().saturating_mul(t_mid.len()) > 2_000_000 {
        return None;
    }

    let m = b_mid.len();
    let n = t_mid.len();
    let mut dp = vec![0u32; (m + 1) * (n + 1)];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i * (n + 1) + j] = if b_mid[i] == t_mid[j] {
                dp[(i + 1) * (n + 1) + (j + 1)] + 1
            } else {
                dp[(i + 1) * (n + 1) + j].max(dp[i * (n + 1) + (j + 1)])
            };
        }
    }

    let mut hunks = Vec::new();
    let mut i = 0;
    let mut j = 0;
    while i < m || j < n {
        if i < m && j < n && b_mid[i] == t_mid[j] {
            i += 1;
            j += 1;
            continue;
        }
        let bs = prefix + i;
        let mut rep = Vec::new();
        while i < m || j < n {
            if i < m && j < n && b_mid[i] == t_mid[j] {
                break;
            }
            if i < m && (j == n || dp[(i + 1) * (n + 1) + j] >= dp[i * (n + 1) + (j + 1)]) {
                i += 1;
            } else {
                rep.push(t_mid[j].to_string());
                j += 1;
            }
        }
        hunks.push(EditHunk { base_start: bs, base_end: prefix + i, replacement: rep });
    }
    Some(hunks)
}

/// 若两边修改无重叠行，则返回自动合并后的文本；存在冲突则返回 `None`。
pub fn three_way_merge(base: &str, local: &str, remote: &str) -> Option<String> {
    if local == remote {
        return Some(local.to_string());
    }
    if local == base {
        return Some(remote.to_string());
    }
    if remote == base {
        return Some(local.to_string());
    }
    let b = split_lines_keep_ending(base);
    let l = split_lines_keep_ending(local);
    let r = split_lines_keep_ending(remote);
    let lh = diff_lines(&b, &l)?;
    let rh = diff_lines(&b, &r)?;

    let mut out = String::new();
    let mut cursor = 0usize;
    let mut li = 0usize;
    let mut ri = 0usize;
    while li < lh.len() || ri < rh.len() {
        let take_left = match (lh.get(li), rh.get(ri)) {
            (Some(a), Some(c)) => {
                let overlap = a.base_start < c.base_end && c.base_start < a.base_end
                    || (a.base_start == a.base_end
                        && c.base_start == c.base_end
                        && a.base_start == c.base_start);
                if overlap {
                    if a.base_start == c.base_start
                        && a.base_end == c.base_end
                        && a.replacement == c.replacement
                    {
                        for line in &b[cursor..a.base_start] {
                            out.push_str(line);
                        }
                        for line in &a.replacement {
                            out.push_str(line);
                        }
                        cursor = a.base_end;
                        li += 1;
                        ri += 1;
                        continue;
                    }
                    return None;
                }
                a.base_start < c.base_start
            }
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => break,
        };
        let hunk = if take_left {
            let h = &lh[li];
            li += 1;
            h
        } else {
            let h = &rh[ri];
            ri += 1;
            h
        };
        for line in &b[cursor..hunk.base_start] {
            out.push_str(line);
        }
        for line in &hunk.replacement {
            out.push_str(line);
        }
        cursor = hunk.base_end;
    }
    for line in &b[cursor..] {
        out.push_str(line);
    }
    Some(out)
}
