use super::share::{ATTACHMENT_LIMIT, FILE_LIMIT, MD_LIMIT, SITE, TOTAL_LIMIT};
use crate::app_url::valid_share;
use crate::remote::{Request, Response};
use anyhow::{Result, ensure};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub title: String,
    pub author: String,
    pub updated_at: String,
    pub version: u64,
    pub(crate) markdown: String,
    files: BTreeMap<String, Attachment>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
struct Attachment { name: String, mime: String, size: u64 }

pub struct Download {
    pub(crate) slug: String,
    pub(crate) source: Source,
    pub(crate) files: BTreeMap<String, (String, Vec<u8>)>,
}

#[derive(Clone, Copy, Debug)]
pub enum Unavailable { Missing, Disabled, Incomplete, Changed, RateLimited }

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for Unavailable {}

impl Source {
    pub fn file_count(&self) -> usize { self.files.len() }

    fn validate(&self) -> Result<()> {
        ensure!(self.version > 0 && !self.title.trim().is_empty() && self.title.chars().count() <= 300
            && self.author.len() <= 2048 && self.updated_at.len() <= 64
            && !self.markdown.trim().is_empty() && self.markdown.len() <= MD_LIMIT, "Invalid share source");
        ensure!(self.files.len() <= ATTACHMENT_LIMIT, "Too many attachments");
        let mut total = 0;
        for (id, file) in &self.files {
            ensure!(fdl_document::share_markdown::attachment_id(&format!("pane-file:{id}")).as_ref() == Some(id)
                && (1..=FILE_LIMIT).contains(&file.size) && file.name.len() <= 255, "Invalid share attachment");
            total += file.size;
        }
        ensure!(total <= TOTAL_LIMIT, "Share attachments are too large");
        let refs: std::collections::BTreeSet<_> = crate::share_markdown::references(&self.markdown).collect();
        ensure!(refs.iter().eq(self.files.keys()), "Share attachments do not match the document");
        Ok(())
    }
}

type SendRequest = dyn Fn(Request, u64) -> crate::remote::Result<Response> + Send + Sync;
pub struct PublicShare { send: Box<SendRequest>, slug: String }

pub fn url(slug: &str) -> String { format!("{SITE}/n/{slug}") }

impl PublicShare {
    pub fn new(slug: String, send: impl Fn(Request, u64) -> crate::remote::Result<Response> + Send + Sync + 'static) -> Result<Self> {
        ensure!(valid_share(&slug), "Invalid share slug");
        Ok(Self { send: Box::new(send), slug })
    }

    fn request(&self, method: &str, resource: &str, limit: u64) -> Result<Vec<u8>> {
        let url = format!("{SITE}/api/public/v1/shares/{}{resource}", self.slug);
        let reply = (self.send)(Request { method: method.into(), url, ..Default::default() }, limit)?;
        match reply.status {
            200 => (),
            403 => return Err(Unavailable::Disabled.into()),
            404 => return Err(Unavailable::Missing.into()),
            409 => return Err(Unavailable::Incomplete.into()),
            429 => return Err(Unavailable::RateLimited.into()),
            status => anyhow::bail!("HTTP {status}"),
        }
        ensure!(reply.body.len() as u64 <= limit, "Share response exceeds its size limit");
        Ok(reply.body)
    }

    pub fn source(&self) -> Result<Source> {
        #[derive(Deserialize)]
        struct Reply { data: Source }
        // JSON escapes can expand the Markdown. The decoded source has its own smaller limit.
        let Reply { data } = serde_json::from_slice(&self.request("GET", "/source", 2 * 1024 * 1024)?)?;
        data.validate()?;
        Ok(data)
    }

    pub fn download(&self, source: Source) -> Result<Download> {
        let mut files = BTreeMap::new();
        for (id, file) in &source.files {
            let bytes = self.request("GET", &format!("/files/{id}"), file.size)?;
            ensure!(bytes.len() as u64 == file.size, "Attachment length changed");
            files.insert(id.clone(), (crate::store::file_name_for(&file.name), bytes));
        }
        if self.source()? != source { return Err(Unavailable::Changed.into()); }
        Ok(Download { slug: self.slug.clone(), source, files })
    }

    pub fn count_import(&self) -> Result<()> {
        self.request("POST", "/import", 64 * 1024)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_uses_one_transport_for_source_and_metrics() {
        use std::sync::{Arc, Mutex};
        let slug = "a".repeat(43);
        let path = format!("{SITE}/api/public/v1/shares/{slug}");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        let share = PublicShare::new(slug, move |req, limit| {
            let body = if req.method == "GET" {
                br#"{"data":{"title":"Note","author":"","version":1,"markdown":"Text","updatedAt":"2026-12-10","files":{}}}"#.to_vec()
            } else { Vec::new() };
            seen.lock().unwrap().push((req.method, req.url, limit));
            Ok(Response { status: 200, body, ..Default::default() })
        }).unwrap();
        let source = share.source().unwrap();
        share.download(source).unwrap();
        share.count_import().unwrap();
        assert_eq!(*requests.lock().unwrap(), [
            ("GET".to_owned(), format!("{path}/source"), 2 * 1024 * 1024),
            ("GET".to_owned(), format!("{path}/source"), 2 * 1024 * 1024),
            ("POST".to_owned(), format!("{path}/import"), 64 * 1024),
        ]);
    }
}
