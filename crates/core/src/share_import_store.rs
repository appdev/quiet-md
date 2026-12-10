use super::*;
use crate::remote::qingyu::{crypto::sha256_hex, share_import::{Download, url}};
use crate::vfs;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalShare {
    pub id: String,
    pub source: ShareSource,
    pub content_hash: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportDecision { New, Current, Update, Edited }

impl ImportDecision {
    pub fn for_version(local: Option<&LocalShare>, version: u64) -> Self {
        match local {
            None => Self::New,
            Some(local) if local.content_hash != local.source.content_hash => Self::Edited,
            Some(local) if version > local.source.version => Self::Update,
            Some(_) => Self::Current,
        }
    }
}

impl Store {
    pub fn local_share(&self, slug: &str) -> Result<Option<LocalShare>> {
        let mut found = self.index.iter().filter_map(|(id, m)| {
            m.source.as_ref().filter(|s| s.share == slug && self.index_has(id)).map(|s| (id, s))
        });
        let Some((id, source)) = found.next() else { return Ok(None) };
        anyhow::ensure!(found.next().is_none(), "此分享在本地有多个关联副本");
        let text = self.read_doc_text(id)?;
        Ok(Some(LocalShare { id: id.clone(), source: source.clone(), content_hash: sha256_hex(text.as_bytes()) }))
    }

    /// Commit a confirmed snapshot under the usual library lock. The old note
    /// and its assets remain available to version history after an overwrite.
    pub fn install_share(&mut self, download: Download, parent: Option<&str>, local: Option<&LocalShare>, detached: bool) -> Result<String> {
        let lock = self.begin_write()?;
        let Download { slug, source, files } = download;
        let existing = self.local_share(&slug)?;
        anyhow::ensure!(detached || existing.as_ref() == local, "确认后本地笔记已变化，请重新打开分享链接");
        let id = local.map(|copy| copy.id.clone()).unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let previous = if local.is_some() {
            anyhow::ensure!(self.kind(&id).is_doc() && !self.is_markdown(&id), "本地笔记已更换存储格式");
            let text = self.read_doc_text(&id)?;
            anyhow::ensure!(local.is_some_and(|copy| copy.content_hash == sha256_hex(text.as_bytes())), "确认后本地笔记已变化，请重新打开分享链接");
            Some(text)
        } else {
            self.validate_folder(None, parent)?;
            None
        };
        if let Some(text) = &previous {
            crate::versions::snapshot(&self.history_base(), &id, "xml", text, crate::time::now_ms(), self.settings().history_limit(), true)?;
        }

        let assets = Self::assets_in(&self.top_dir);
        let batch = format!("share-{}-{}", &sha256_hex(id.as_bytes())[..16], uuid::Uuid::new_v4());
        let asset_rel = format!("{}/{batch}", if self.flat { "assets" } else { ASSETS });
        let asset_dir = assets.join(batch);
        let mut names = BTreeMap::new();
        if !files.is_empty() {
            anyhow::ensure!(!assets.fs_symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()), OUTSIDE);
            vfs::create_dir_all(&assets)?;
            anyhow::ensure!(assets.fs_canonicalize()?.starts_with(self.top_dir.fs_canonicalize()?), OUTSIDE);
            vfs::create_dir(&asset_dir)?;
            for (i, (key, (name, bytes))) in files.into_iter().enumerate() {
                let name = format!("{}-{}", i + 1, name.replace(['#', '%'], "_"));
                if let Err(error) = self.write_file(&asset_dir.join(&name), &bytes) {
                    let _ = vfs::remove_dir_all(&asset_dir);
                    return Err(error);
                }
                names.insert(key, format!("{asset_rel}/{name}"));
            }
        }

        let old_meta = self.index.get(&id).cloned();
        if local.is_none() { self.register_document(&id, &source.title, parent); }
        let dir = self.doc_dir(&id);
        let share_url = url(&slug);
        let link = |href: &str, file: Option<&str>| {
            if let Some(asset) = fdl_document::share_markdown::attachment_id(href).and_then(|key| names.get(&key)) {
                return Some(if file.is_some() { asset.clone() } else { relative(&dir, asset) });
            }
            if file.is_some() { return None }
            if let Some(slug) = href.strip_prefix("/n/").filter(|s| crate::app_url::valid_share(s)) { return Some(url(slug)); }
            (crate::paste::link_ok(href) || href.starts_with('#') || href.starts_with("tel:")).then(|| href.into())
        };
        let doc = crate::share_markdown::import_document(&source.markdown, &source.title, &source.author, &share_url, &link);
        let text = self.serialize_doc(&id, &doc, previous.as_deref());
        self.index.get_mut(&id).unwrap().source = (!detached).then(|| ShareSource {
            share: slug, version: source.version, content_hash: sha256_hex(text.as_bytes()),
        });

        let path = self.path(&id);
        self.name_later.set(Some(false));
        let saved = self.write_doc_against(&id, &doc, previous.clone(), true);
        let rename = self.name_later.take().unwrap_or(false);
        if let Err(error) = saved {
            // File I/O and the index are separate writes. Restore the old file
            // if the new XML landed but saving the index failed.
            let on_disk = vfs::read_to_string(&path).ok();
            let rolled_back = on_disk.as_deref() != Some(&text) || match &previous {
                Some(old) => self.write_file(&path, old.as_bytes()).is_ok(),
                None => vfs::remove_file(&path).is_ok(),
            };
            if rolled_back {
                if let Some(meta) = old_meta { self.index.insert(id, meta); } else { self.index.remove(&id); }
                let _ = self.save_index();
                if !names.is_empty() { let _ = vfs::remove_dir_all(&asset_dir); }
            }
            return Err(error);
        }
        if rename && let Err(error) = self.follow_title(&id, &source.title, true) {
            self.warnings.push(format!("未能按标题重命名文件：{error}"));
        }
        if local.is_none() {
            self.record_file_change(&id, None);
            drop(lock);
            if let Err(error) = self.place_new(&id, parent) { self.warnings.push(format!("未能更新笔记排序：{error}")); }
        }
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::BlockKind;

    const FILE: &str = "550e8400-e29b-41d4-a716-446655440000";
    fn slug() -> String { "s".repeat(43) }

    struct TempLibrary(PathBuf);
    impl TempLibrary {
        fn new() -> Self { Self(vfs::temp_dir().join(format!("quiet-share-test-{}", uuid::Uuid::new_v4()))) }
        fn open(&self) -> Store { Store::open_at(self.0.clone()).unwrap() }
    }
    impl Drop for TempLibrary {
        fn drop(&mut self) { let _ = vfs::remove_dir_all(&self.0); }
    }

    fn snapshot(version: u64) -> Download {
        let text = format!("See [the attachment](pane-file:{FILE})");
        let xml = format!(r#"<grid><column ratio="1"><callout emoji="!"><p><span text-color="red">Version {version}</span></p></callout><img src="pane-file:{FILE}"/></column><column ratio="1"><table><tr><td><p>Cell</p></td></tr></table><p><a href="pane-file:{FILE}">Download</a></p><img src="/private/path.png"/><p><a href="file:///private/note.md">Private</a></p></column></grid>"#);
        let markdown = fdl_document::share_markdown::append_layout(text, &xml, 256 * 1024);
        Download {
            slug: slug(), source: serde_json::from_value(serde_json::json!({
                "title":"Shared note","markdown":markdown,"author":"Test Author","version":version,
                "updatedAt":"2026-12-10T00:00:00Z","files":{(FILE):{"name":"sample.txt","mime":"text/plain","size":3}}
            })).unwrap(), files: BTreeMap::from([(FILE.into(), ("sample.txt".into(), b"abc".to_vec()))]),
        }
    }

    #[test]
    fn first_import_preserves_layout_assets_and_attribution() {
        let library = TempLibrary::new();
        let mut store = library.open();
        let folder = store.create_folder("Destination", None).unwrap();
        assert_eq!(ImportDecision::for_version(None, 1), ImportDecision::New);
        let id = store.install_share(snapshot(1), Some(&folder), None, false).unwrap();
        assert_eq!(store.index[&id].parent.as_deref(), Some(folder.as_str()));
        let doc = store.load(&id).unwrap();
        let xml = docxml::serialize(&doc);
        assert!(matches!(doc.blocks[0].kind, BlockKind::Grid));
        assert!(xml.contains("text-color=\"red\"") && xml.contains("<table"));
        assert!(!xml.contains("pane-file:") && !xml.contains("/private/"));
        assert_eq!(doc.asset_sources().len(), 1);
        let asset = PathBuf::from(&doc.asset_sources()[0]);
        assert!(asset.starts_with(Store::assets_in(&library.0)));
        assert_eq!(vfs::read(asset).unwrap(), b"abc");
        assert!(doc.links()[0].starts_with("../.assets/"));
        let props = doc.props.unwrap();
        assert!(props.contains("来源:") && props.contains("作者:") && props.contains(&url(&slug())) && props.contains("Test Author"));
        let new = library.open();
        let copy = new.local_share(&slug()).unwrap().unwrap();
        assert_eq!(copy.id, id);
        assert_eq!(copy.source.content_hash, copy.content_hash);
    }

    #[test]
    fn all_block_fixture_round_trips_its_public_layout() {
        let library = TempLibrary::new();
        let mut store = library.open();
        let original = docxml::parse(include_str!("../tests/fixtures/all-blocks.xml")).unwrap();
        let mut download = snapshot(1);
        let markdown = download.source.markdown.clone();
        let visible = fdl_document::share_markdown::visible(&markdown);
        download.source.markdown = crate::share_markdown::export_layout(&original, visible.into(), &library.0, &|href, file| {
            if file.is_some() { Some(format!("pane-file:{FILE}")) } else { crate::paste::link_ok(href).then(|| href.into()) }
        }, 256 * 1024);
        assert!(fdl_document::share_markdown::parts(&download.source.markdown).1.is_some());
        let public = fdl_document::share_markdown::parse(&download.source.markdown, &download.source.title);
        let kinds = |doc: &Document| {
            let mut kinds = Vec::new();
            doc.for_each_block(|block| kinds.push(std::mem::discriminant(&block.kind)));
            kinds
        };
        let id = store.install_share(download, None, None, false).unwrap();
        let restored = store.load(&id).unwrap();
        assert_eq!(kinds(&restored), kinds(&public));
        assert_eq!(restored.plain_text(), public.plain_text());
        assert!(restored.comments.is_empty() && restored.cover.is_none());
        assert!(restored.asset_sources().iter().all(|src| src.starts_with(Store::assets_in(&library.0).to_str().unwrap())));
    }

    #[test]
    fn same_version_is_current() {
        let library = TempLibrary::new();
        let mut store = library.open();
        let mut unsigned = snapshot(1);
        unsigned.source.author.clear();
        let id = store.install_share(unsigned, None, None, false).unwrap();
        let properties = store.load(&id).unwrap().props.unwrap();
        assert!(properties.contains("来源:") && !properties.contains("作者:"));
        let local = store.local_share(&slug()).unwrap().unwrap();
        assert_eq!(ImportDecision::for_version(Some(&local), 1), ImportDecision::Current);
    }

    #[test]
    fn newer_version_updates_the_same_note() {
        let library = TempLibrary::new();
        let mut store = library.open();
        let id = store.install_share(snapshot(1), None, None, false).unwrap();
        let copy = store.local_share(&slug()).unwrap().unwrap();
        assert_eq!(ImportDecision::for_version(Some(&copy), 2), ImportDecision::Update);
        assert_eq!(store.install_share(snapshot(2), None, Some(&copy), false).unwrap(), id);
        let updated = store.local_share(&slug()).unwrap().unwrap();
        assert_eq!(ImportDecision::for_version(Some(&updated), 2), ImportDecision::Current);
        assert!(store.load(&id).unwrap().plain_text().contains("Version 2"));
    }

    #[test]
    fn edited_version_can_be_preserved_or_replaced_with_history() {
        let library = TempLibrary::new();
        let mut store = library.open();
        let id = store.install_share(snapshot(1), None, None, false).unwrap();
        let stale = store.local_share(&slug()).unwrap().unwrap();
        let mut doc = store.load(&id).unwrap();
        doc.blocks.push(crate::model::Block::text("My local edits"));
        store.save(&id, &doc).unwrap();
        assert!(store.install_share(snapshot(2), None, Some(&stale), false).is_err());
        let edited = store.local_share(&slug()).unwrap().unwrap();
        assert_eq!(ImportDecision::for_version(Some(&edited), 1), ImportDecision::Edited);
        let detached = store.install_share(snapshot(2), None, None, true).unwrap();
        assert!(store.index[&detached].source.is_none());
        assert!(store.load(&id).unwrap().plain_text().contains("My local edits"));
        let duplicate = store.duplicate(&id, "Duplicate").unwrap();
        assert!(store.index[&duplicate].source.is_none());
        store.install_share(snapshot(2), None, Some(&edited), false).unwrap();
        let latest = &store.versions(&id)[0];
        assert!(store.version_text(&id, &latest.name).unwrap().contains("My local edits"));
    }

    #[test]
    fn trash_is_ignored_and_restore_keeps_only_one_tracked_copy() {
        let library = TempLibrary::new();
        let mut store = library.open();
        let first = store.install_share(snapshot(1), None, None, false).unwrap();
        store.delete(&first, None).unwrap();
        assert!(store.local_share(&slug()).unwrap().is_none());
        store.restore(&first).unwrap();
        assert_eq!(store.local_share(&slug()).unwrap().unwrap().id, first);
        store.delete(&first, None).unwrap();
        let second = store.install_share(snapshot(2), None, None, false).unwrap();
        assert_ne!(first, second);
        store.restore(&first).unwrap();
        assert!(store.index[&first].source.is_none());
        assert_eq!(store.local_share(&slug()).unwrap().unwrap().id, second);
    }
}
