//! 轻羽云存储 v2 适配层（同步版）：
//! - 读取：临时 STS 凭证 + AWS SigV4 直连 S3/TOS（自动续期，403 转 ListObjectsV2 判不存在）。
//! - 写入/删除：走轻羽账号 API `upload-authorize` → 预签名 PUT → `upload-complete` / `objects-delete`。

use super::api::{now_secs, ApiClient, StorageConfig, UploadGrantRequest};
use super::crypto::{hex_lower, md5_base64, sha256_hex};
use crate::remote::{Http, Request};
use chrono::{DateTime, Utc};
use quick_xml::{events::Event, Reader};
use ring::hmac;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use url::Url;

#[cfg(not(target_family = "wasm"))]
mod custom;
#[cfg(not(target_family = "wasm"))]
pub use custom::{CustomS3Config, CustomS3Store};

pub const MAX_WHOLE_OBJECT_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug)]
pub enum GetResult {
    Absent,
    Unchanged,
    Found { body: Vec<u8>, etag: Option<String> },
}

pub trait ObjectStore: Send + Sync {
    fn repository(&self) -> &str;
    fn conditional_writes(&self) -> bool { true }
    fn max_whole_object_bytes(&self) -> Option<usize> {
        Some(MAX_WHOLE_OBJECT_BYTES)
    }
    fn get(&self, rel_path: &str) -> Result<Option<Vec<u8>>, String>;
    fn get_if_changed(&self, rel_path: &str, etag: Option<&str>) -> Result<GetResult, String>;
    fn put(&self, rel_path: &str, body: Vec<u8>) -> Result<(), String>;
    fn put_if_absent(&self, rel_path: &str, body: Vec<u8>) -> Result<bool, String>;
    fn put_if_match(&self, rel_path: &str, body: Vec<u8>, etag: Option<&str>) -> Result<bool, String>;
    fn exists(&self, rel_path: &str) -> Result<bool, String>;
    fn delete(&self, rel_path: &str) -> Result<(), String>;
}

// ---------- AWS SigV4 ----------

fn uri_encode(input: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'_' | b'.' | b'~')
            || (!encode_slash && b == b'/');
        if keep {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let k = hmac::Key::new(hmac::HMAC_SHA256, key);
    let tag = hmac::sign(&k, data);
    let mut out = [0u8; 32];
    out.copy_from_slice(tag.as_ref());
    out
}

pub fn sign_s3_request(
    cfg: &StorageConfig,
    method: &str,
    full_key: &str,
    query: &BTreeMap<String, String>,
    extra_headers: &BTreeMap<String, String>,
    body: Option<&[u8]>,
) -> Result<Request, String> {
    let base = Url::parse(&cfg.endpoint).map_err(|_| "S3 地址格式无效".to_owned())?;
    let base_path = base.path().trim_end_matches('/');
    let host_only = base.host_str().ok_or("S3 地址缺少主机名")?;
    let port_suffix = base.port().map(|p| format!(":{p}")).unwrap_or_default();

    let (host_header, raw_path) = if cfg.force_path_style {
        let mut p = format!("{base_path}/{}", cfg.bucket);
        if !full_key.is_empty() {
            p.push('/');
            p.push_str(full_key);
        }
        (format!("{host_only}{port_suffix}"), p)
    } else {
        let mut p = base_path.to_owned();
        if !full_key.is_empty() {
            p.push('/');
            p.push_str(full_key);
        } else if p.is_empty() {
            p.push('/');
        }
        (format!("{}.{host_only}{port_suffix}", cfg.bucket), p)
    };

    let canonical_uri = if raw_path.starts_with('/') {
        uri_encode(&raw_path, false)
    } else {
        format!("/{}", uri_encode(&raw_path, false))
    };
    let canonical_query: String = query
        .iter()
        .map(|(k, v)| format!("{}={}", uri_encode(k, true), uri_encode(v, true)))
        .collect::<Vec<_>>()
        .join("&");

    let now: DateTime<Utc> = SystemTime::now().into();
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = now.format("%Y%m%d").to_string();
    let payload_hash = sha256_hex(body.unwrap_or(&[]));

    let mut headers = BTreeMap::<String, String>::new();
    headers.insert("host".into(), host_header.clone());
    headers.insert("x-amz-content-sha256".into(), payload_hash.clone());
    headers.insert("x-amz-date".into(), amz_date.clone());
    if !cfg.session_token.is_empty() {
        headers.insert("x-amz-security-token".into(), cfg.session_token.clone());
    }
    for (k, v) in extra_headers {
        headers.insert(k.to_lowercase(), v.trim().to_owned());
    }

    let signed_headers: String = headers.keys().cloned().collect::<Vec<_>>().join(";");
    let canonical_headers: String = headers.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let credential_scope = format!("{date_stamp}/{}/s3/aws4_request", cfg.region);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let k_date = hmac_sha256(
        format!("AWS4{}", cfg.secret_access_key).as_bytes(),
        date_stamp.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, cfg.region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex_lower(&hmac_sha256(&k_signing, string_to_sign.as_bytes()));

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
        cfg.access_key_id
    );

    let mut url = format!("{}://{host_header}{canonical_uri}", base.scheme());
    if !canonical_query.is_empty() {
        url.push('?');
        url.push_str(&canonical_query);
    }

    let mut out_headers = Vec::with_capacity(headers.len());
    for (k, v) in headers {
        if k != "host" {
            out_headers.push((k, v));
        }
    }
    out_headers.push(("authorization".into(), authorization));

    Ok(Request {
        method: method.to_string(),
        url,
        headers: out_headers,
        body: body.map(|b| b.to_vec()),
    })
}

fn parse_list_keys(xml: &str) -> Vec<String> {
    let mut reader = Reader::from_str(xml);
    let mut keys = Vec::new();
    let mut in_contents = false;
    let mut in_key = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if e.name().as_ref() == b"Contents" {
                    in_contents = true;
                } else if in_contents && e.name().as_ref() == b"Key" {
                    in_key = true;
                }
            }
            Ok(Event::End(e)) => {
                if e.name().as_ref() == b"Contents" {
                    in_contents = false;
                    in_key = false;
                } else if e.name().as_ref() == b"Key" {
                    in_key = false;
                }
            }
            Ok(Event::Text(t)) if in_key => {
                if let Ok(text) = t.unescape() {
                    keys.push(text.into_owned());
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    keys
}

// ---------- CloudV2Store ----------

pub struct CloudV2Store<H: Http + Send + Sync> {
    api: Arc<ApiClient<H>>,
    cloud_prefix: String,
    vault_prefix: String,
    repository: String,
    config_version: u64,
    current: Mutex<StorageConfig>,
}

impl<H: Http + Send + Sync> CloudV2Store<H> {
    pub fn connect(api: Arc<ApiClient<H>>) -> Result<Self, String> {
        let cfg = api.storage_config(None).map_err(|e| e.to_string())?;
        let cloud_prefix = cfg.prefix.clone();
        let vault_prefix = format!("{cloud_prefix}vault-v2");
        let repository = cfg.repository.clone();
        let config_version = cfg.config_version;
        Ok(Self {
            api,
            cloud_prefix,
            vault_prefix,
            repository,
            config_version,
            current: Mutex::new(cfg),
        })
    }

    fn cloud_object_key(&self, rel_path: &str) -> String {
        let rel = rel_path.trim_start_matches('/');
        if rel.is_empty() {
            return String::new();
        }
        if rel == "qingyu-key.json" {
            return format!("{}qingyu-key.json", self.cloud_prefix);
        }
        format!("{}/{rel}", self.vault_prefix.trim_matches('/'))
    }

    fn renew_if_needed(&self, rejected_key: Option<&str>) -> Result<StorageConfig, String> {
        let mut guard = self.current.lock().unwrap();
        let expiring = guard.credentials_expire_at.saturating_sub(now_secs()) <= 120;
        let rejected_matches = rejected_key.is_some_and(|k| k == guard.access_key_id);
        if expiring || rejected_matches {
            let next = self
                .api
                .storage_config(rejected_key)
                .map_err(|e| e.to_string())?;
            if next.prefix != self.cloud_prefix
                || next.config_version != self.config_version
                || next.repository != self.repository
            {
                return Err("storage_config_changed: 云存储配置已变更，请重新同步".into());
            }
            *guard = next;
        }
        Ok(guard.clone())
    }

    fn list_exact_exists(&self, cfg: &StorageConfig, full_key: &str) -> Result<bool, String> {
        let mut q = BTreeMap::new();
        q.insert("list-type".into(), "2".into());
        q.insert("prefix".into(), full_key.to_string());
        q.insert("max-keys".into(), "1".into());
        let req = sign_s3_request(cfg, "GET", "", &q, &BTreeMap::new(), None)?;
        let resp = self.api.http.send(req).map_err(|e| e.to_string())?;
        if resp.status >= 200 && resp.status < 300 {
            let xml = String::from_utf8_lossy(&resp.body);
            Ok(parse_list_keys(&xml).iter().any(|k| k == full_key))
        } else {
            Err(format!("列举对象失败 (HTTP {})", resp.status))
        }
    }

    fn presigned_put(
        &self,
        rel_path: &str,
        body: Vec<u8>,
        if_match: Option<String>,
        if_none_match: Option<String>,
    ) -> Result<bool, String> {
        let key = self.cloud_object_key(rel_path);
        let grant_req = UploadGrantRequest {
            key,
            size: body.len() as u64,
            md5: md5_base64(&body),
            if_match,
            if_none_match,
        };
        let reply = self
            .api
            .upload_authorize(self.config_version, &[grant_req])
            .map_err(|e| e.to_string())?;
        let grant = reply
            .grants
            .into_iter()
            .next()
            .ok_or_else(|| "服务端未返回上传授权".to_owned())?;

        let headers: Vec<(String, String)> = grant.headers.into_iter().collect();
        let put_req = Request {
            method: "PUT".into(),
            url: grant.url,
            headers,
            body: Some(body),
        };
        let resp = self.api.http.send(put_req).map_err(|e| e.to_string())?;
        if resp.status == 409 || resp.status == 412 {
            return Ok(false);
        }
        if resp.status < 200 || resp.status >= 300 {
            return Err(format!("上传对象失败 (HTTP {})", resp.status));
        }
        // 通知服务端确认上传
        let _ = self.api.upload_complete(self.config_version, &[grant.id]);
        Ok(true)
    }
}

impl<H: Http + Send + Sync> ObjectStore for CloudV2Store<H> {
    fn repository(&self) -> &str {
        &self.repository
    }

    fn get(&self, rel_path: &str) -> Result<Option<Vec<u8>>, String> {
        match self.get_if_changed(rel_path, None)? {
            GetResult::Found { body, .. } => Ok(Some(body)),
            GetResult::Absent | GetResult::Unchanged => Ok(None),
        }
    }

    fn get_if_changed(&self, rel_path: &str, etag: Option<&str>) -> Result<GetResult, String> {
        let full_key = self.cloud_object_key(rel_path);
        for attempt in 0..2 {
            let cfg = self.renew_if_needed(None)?;
            let mut extra = BTreeMap::new();
            if let Some(tag) = etag {
                extra.insert("if-none-match".into(), tag.to_string());
            }
            let req = sign_s3_request(&cfg, "GET", &full_key, &BTreeMap::new(), &extra, None)?;
            let resp = self.api.http.send(req).map_err(|e| e.to_string())?;
            match resp.status {
                200..=299 => {
                    let out_etag = resp.header("etag").map(|s| s.to_string());
                    return Ok(GetResult::Found { body: resp.body, etag: out_etag });
                }
                304 => return Ok(GetResult::Unchanged),
                404 => return Ok(GetResult::Absent),
                403 => {
                    // 只读 STS 在对象不存在时可能返回 403，通过 ListObjectsV2 区分不存在还是凭据失效
                    if let Ok(false) = self.list_exact_exists(&cfg, &full_key) {
                        return Ok(GetResult::Absent);
                    }
                    if attempt == 0 {
                        let _ = self.renew_if_needed(Some(&cfg.access_key_id))?;
                        continue;
                    }
                    return Err("云存储访问被拒绝 (HTTP 403)".into());
                }
                s => return Err(format!("读取远端对象失败 (HTTP {s})")),
            }
        }
        Err("读取远端对象重试失败".into())
    }

    fn put(&self, rel_path: &str, body: Vec<u8>) -> Result<(), String> {
        let _ = self.presigned_put(rel_path, body, None, None)?;
        Ok(())
    }

    fn put_if_absent(&self, rel_path: &str, body: Vec<u8>) -> Result<bool, String> {
        self.presigned_put(rel_path, body, None, Some("*".into()))
    }

    fn put_if_match(
        &self,
        rel_path: &str,
        body: Vec<u8>,
        etag: Option<&str>,
    ) -> Result<bool, String> {
        match etag {
            Some(tag) => self.presigned_put(rel_path, body, Some(tag.to_string()), None),
            None => self.presigned_put(rel_path, body, None, Some("*".into())),
        }
    }

    fn exists(&self, rel_path: &str) -> Result<bool, String> {
        let full_key = self.cloud_object_key(rel_path);
        let cfg = self.renew_if_needed(None)?;
        self.list_exact_exists(&cfg, &full_key)
    }

    fn delete(&self, rel_path: &str) -> Result<(), String> {
        let full_key = self.cloud_object_key(rel_path);
        self.api
            .objects_delete(self.config_version, &[full_key])
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

/// 内存对象存储，用于单元测试端到端同步逻辑。
#[cfg(test)]
#[derive(Default)]
pub struct MemoryStore {
    pub repo: String,
    pub objects: Mutex<BTreeMap<String, (Vec<u8>, String)>>,
}

#[cfg(test)]
impl MemoryStore {
    pub fn new(repo: &str) -> Self {
        Self { repo: repo.to_string(), objects: Mutex::new(BTreeMap::new()) }
    }
}

#[cfg(test)]
impl ObjectStore for MemoryStore {
    fn repository(&self) -> &str {
        &self.repo
    }

    fn get(&self, rel_path: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self.objects.lock().unwrap().get(rel_path).map(|(b, _)| b.clone()))
    }

    fn get_if_changed(&self, rel_path: &str, etag: Option<&str>) -> Result<GetResult, String> {
        let guard = self.objects.lock().unwrap();
        match guard.get(rel_path) {
            None => Ok(GetResult::Absent),
            Some((body, tag)) => {
                if etag.is_some_and(|t| t == tag) {
                    Ok(GetResult::Unchanged)
                } else {
                    Ok(GetResult::Found { body: body.clone(), etag: Some(tag.clone()) })
                }
            }
        }
    }

    fn put(&self, rel_path: &str, body: Vec<u8>) -> Result<(), String> {
        let tag = format!("\"{}\"", &sha256_hex(&body)[..16]);
        self.objects.lock().unwrap().insert(rel_path.to_string(), (body, tag));
        Ok(())
    }

    fn put_if_absent(&self, rel_path: &str, body: Vec<u8>) -> Result<bool, String> {
        let mut guard = self.objects.lock().unwrap();
        if guard.contains_key(rel_path) {
            return Ok(false);
        }
        let tag = format!("\"{}\"", &sha256_hex(&body)[..16]);
        guard.insert(rel_path.to_string(), (body, tag));
        Ok(true)
    }

    fn put_if_match(
        &self,
        rel_path: &str,
        body: Vec<u8>,
        etag: Option<&str>,
    ) -> Result<bool, String> {
        let mut guard = self.objects.lock().unwrap();
        match (etag, guard.get(rel_path)) {
            (None, Some(_)) => return Ok(false),
            (Some(want), Some((_, have))) if want != have => return Ok(false),
            (Some(_), None) => return Ok(false),
            _ => {}
        }
        let tag = format!("\"{}\"", &sha256_hex(&body)[..16]);
        guard.insert(rel_path.to_string(), (body, tag));
        Ok(true)
    }

    fn exists(&self, rel_path: &str) -> Result<bool, String> {
        Ok(self.objects.lock().unwrap().contains_key(rel_path))
    }

    fn delete(&self, rel_path: &str) -> Result<(), String> {
        self.objects.lock().unwrap().remove(rel_path);
        Ok(())
    }
}
