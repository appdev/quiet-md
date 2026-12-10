use super::{GetResult, ObjectStore, parse_list_keys, sign_s3_request};
use crate::remote::Response;
use super::super::api::StorageConfig;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use url::{Host, Url};

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CustomS3Config {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub force_path_style: bool,
}

impl CustomS3Config {
    pub fn validate(&mut self) -> Result<(), String> {
        let endpoint = Url::parse(self.endpoint.trim()).map_err(|_| "S3 地址格式不对")?;
        let lan = match endpoint.host() {
            Some(Host::Ipv4(ip)) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
            Some(Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
            Some(Host::Domain(name)) => name == "localhost",
            None => false,
        };
        if !(endpoint.scheme() == "https" || endpoint.scheme() == "http" && lan)
            || endpoint.host().is_none() || !endpoint.username().is_empty() || endpoint.password().is_some()
            || endpoint.query().is_some() || endpoint.fragment().is_some()
        {
            return Err("请使用 HTTPS；HTTP 只能用于局域网 IP 或 localhost".into());
        }
        if !self.force_path_style && endpoint.host_str().is_some_and(|host| host.parse::<IpAddr>().is_ok() || host.starts_with('[')) {
            return Err("用 IP 地址连接 S3 时要打开 Path-style".into());
        }
        self.endpoint = endpoint.to_string().trim_end_matches('/').to_owned();
        self.region = self.region.trim().to_owned();
        self.bucket = self.bucket.trim().to_owned();
        self.prefix = self.prefix.trim().trim_matches('/').to_owned();
        self.access_key_id = self.access_key_id.trim().to_owned();
        self.secret_access_key = self.secret_access_key.trim().to_owned();
        let name = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
        if !name(&self.region) || !name(&self.bucket) || matches!(self.bucket.as_str(), "." | "..")
            || self.access_key_id.is_empty() || self.access_key_id.bytes().any(|b| b.is_ascii_control() || b.is_ascii_whitespace() || b"/,".contains(&b))
            || self.secret_access_key.is_empty()
        {
            return Err("请填写有效的 Region、存储桶、Access Key ID 和 Secret Access Key".into());
        }
        if !self.prefix.is_empty() && self.prefix.split('/').any(|part| !name(part) || matches!(part, "." | "..")) {
            return Err("路径前缀只能包含字母、数字、点、下划线和连字符".into());
        }
        Ok(())
    }
}

pub struct CustomS3Store {
    config: StorageConfig,
    http: ureq::Agent,
    fallback: AtomicBool,
}

impl CustomS3Store {
    pub fn connect(mut config: CustomS3Config) -> Result<Self, String> {
        config.validate()?;
        let CustomS3Config { endpoint, region, bucket, prefix, access_key_id, secret_access_key, force_path_style } = config;
        // QingYu's S3 profiles store the key and manifest directly under prefix, and use it as key AAD.
        let repository = prefix.clone();
        let prefix = if prefix.is_empty() { prefix } else { format!("{prefix}/") };
        let config = StorageConfig {
            protocol_version: 2, provider: "s3".into(), endpoint, region, bucket, prefix, repository,
            config_version: 0, access_key_id, secret_access_key, session_token: String::new(),
            credentials_expire_at: 0, force_path_style, concurrent_reqs: 1,
        };
        let http = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0)
            .proxy(None).timeout_connect(Some(Duration::from_secs(10)))
            .timeout_per_read(Some(Duration::from_secs(60))).timeout_per_write(Some(Duration::from_secs(60)))
            .build().into();
        let store = Self { config, http, fallback: AtomicBool::new(false) };
        store.list(&store.config.prefix)?;
        Ok(store)
    }

    fn request(&self, method: &str, key: &str, query: BTreeMap<String, String>,
        headers: BTreeMap<String, String>, body: Option<&[u8]>) -> Result<Response, String> {
        let signed = sign_s3_request(&self.config, method, key, &query, &headers, body)?;
        let mut request = ureq::http::Request::builder().method(method).uri(signed.url);
        for (name, value) in signed.headers { request = request.header(name, value); }
        // S3-compatible servers can require a fixed Content-Length for ordinary SigV4 PUT.
        let mut reply = match signed.body {
            Some(body) => self.http.run(request.header("content-length", body.len()).body(body).map_err(|_| "S3 请求无效")?),
            None => self.http.run(request.body(()).map_err(|_| "S3 请求无效")?),
        }.map_err(|e| format!("连不上 S3：{e}"))?;
        let status = reply.status().as_u16();
        let headers = reply.headers().iter().filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_owned()))).collect();
        let limit = if (200..300).contains(&status) { u64::MAX } else { 64 * 1024 };
        let body = reply.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| e.to_string())?;
        Ok(Response { status, headers, body })
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>, String> {
        let query = [("list-type".into(), "2".into()), ("max-keys".into(), "1".into()), ("prefix".into(), prefix.into())].into();
        let reply = self.request("GET", "", query, BTreeMap::new(), None)?;
        Self::ok(&reply)?;
        Ok(parse_list_keys(&String::from_utf8_lossy(&reply.body)))
    }

    fn ok(reply: &Response) -> Result<(), String> {
        let body = String::from_utf8_lossy(&reply.body);
        match reply.status {
            200..=299 => Ok(()),
            _ if body.contains("<Code>NoSuchBucket</Code>") => Err("存储桶不存在".into()),
            _ if ["SignatureDoesNotMatch", "InvalidAccessKeyId", "AuthorizationHeaderMalformed"].iter()
                .any(|code| body.contains(&format!("<Code>{code}</Code>"))) => Err("S3 拒绝了签名，请检查密钥和 Region".into()),
            401 | 403 => Err("S3 拒绝访问这个存储桶或对象".into()),
            301 | 307 | 308 => Err("S3 重定向了请求，请检查地址和 Region".into()),
            status => Err(format!("S3 请求失败（HTTP {status}）")),
        }
    }

    fn key(&self, path: &str) -> String { format!("{}{path}", self.config.prefix) }

    fn conditional_put(&self, path: &str, bytes: Vec<u8>, etag: Option<&str>) -> Result<bool, String> {
        let key = self.key(path);
        if !self.fallback.load(Ordering::Relaxed) {
            let (header, value) = etag.map_or(("if-none-match", "*"), |tag| ("if-match", tag));
            let reply = self.request("PUT", &key, BTreeMap::new(), [(header.into(), value.into())].into(), Some(&bytes))?;
            let unsupported = matches!(reply.status, 405 | 501) || reply.status == 400
                && String::from_utf8_lossy(&reply.body).contains("<Code>NotImplemented</Code>");
            if !unsupported {
                if matches!(reply.status, 409 | 412) { return Ok(false); }
                return Self::ok(&reply).map(|()| true);
            }
            self.fallback.store(true, Ordering::Relaxed);
        }
        if path == super::super::crypto::KEY_FILE_PATH {
            return Err("S3 不支持条件写入，无法安全创建数据仓库密钥".into());
        }
        // shortcut: HEAD + PUT cannot prevent concurrent writers, use an endpoint with conditional PUT for CAS.
        let head = self.request("HEAD", &key, BTreeMap::new(), BTreeMap::new(), None)?;
        let matches = match head.status {
            404 => etag.is_none(),
            403 if !self.exists(path)? => etag.is_none(),
            _ => { Self::ok(&head)?; etag.is_some_and(|tag| head.header("etag") == Some(tag)) }
        };
        if !matches { return Ok(false); }
        self.put(path, bytes)?;
        Ok(true)
    }
}

impl ObjectStore for CustomS3Store {
    fn repository(&self) -> &str { &self.config.repository }
    fn max_whole_object_bytes(&self) -> Option<usize> { None }
    fn conditional_writes(&self) -> bool { !self.fallback.load(Ordering::Relaxed) }
    fn get(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(match self.get_if_changed(path, None)? {
            GetResult::Found { body, .. } => Some(body),
            _ => None,
        })
    }
    fn get_if_changed(&self, path: &str, etag: Option<&str>) -> Result<GetResult, String> {
        let headers = etag.map(|tag| [("if-none-match".into(), tag.into())].into()).unwrap_or_default();
        let reply = self.request("GET", &self.key(path), BTreeMap::new(), headers, None)?;
        match reply.status {
            304 => Ok(GetResult::Unchanged),
            404 => Ok(GetResult::Absent),
            403 if !self.exists(path)? => Ok(GetResult::Absent),
            _ => {
                Self::ok(&reply)?;
                let etag = reply.header("etag").map(str::to_owned);
                Ok(GetResult::Found { body: reply.body, etag })
            }
        }
    }
    fn put(&self, path: &str, body: Vec<u8>) -> Result<(), String> {
        Self::ok(&self.request("PUT", &self.key(path), BTreeMap::new(), BTreeMap::new(), Some(&body))?)
    }
    fn put_if_absent(&self, path: &str, body: Vec<u8>) -> Result<bool, String> { self.conditional_put(path, body, None) }
    fn put_if_match(&self, path: &str, body: Vec<u8>, etag: Option<&str>) -> Result<bool, String> { self.conditional_put(path, body, etag) }
    fn exists(&self, path: &str) -> Result<bool, String> {
        let key = self.key(path);
        Ok(self.list(&key)?.contains(&key))
    }
    fn delete(&self, path: &str) -> Result<(), String> {
        Self::ok(&self.request("DELETE", &self.key(path), BTreeMap::new(), BTreeMap::new(), None)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_s3_targets_before_sending_credentials() {
        let mut config = CustomS3Config {
            endpoint: "http://127.0.0.1:9000/".into(), region: " auto ".into(),
            bucket: "notes".into(), prefix: " /quiet/vault/ ".into(), access_key_id: "key".into(),
            secret_access_key: "secret".into(), force_path_style: true,
        };
        config.validate().unwrap();
        assert_eq!(config.endpoint, "http://127.0.0.1:9000");
        assert_eq!(config.prefix, "quiet/vault");
        assert_eq!(config.region, "auto");
        for endpoint in ["http://public.example", "https://a:b@s3.example", "https://s3.example/?next=other"] {
            config.endpoint = endpoint.into();
            assert!(config.validate().is_err(), "{endpoint}");
        }
    }
}
