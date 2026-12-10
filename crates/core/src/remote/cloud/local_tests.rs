//! The runtime's shared part against [`FakeCloud`]: two devices, each with
//! its own home (as two computers), syncing temporary folders.

use super::*;
use crate::remote::cloud::FakeCloud;
use crate::remote::cloud::status::{Phase, Reason, SyncState};
use crate::vfs;
use std::cell::RefCell;
use std::collections::BTreeMap;

const BASE: &str = "https://api.fake.test";

fn temp(what: &str) -> PathBuf {
    let p = vfs::temp_dir().join(format!("quiet-cloud-local-{what}-{}", uuid::Uuid::new_v4()));
    vfs::create_dir_all(&p).unwrap();
    p
}

/// One computer: its home, its folder, signed in to the fake service.
struct Pc { home: Home, cloud: Arc<FakeCloud>, root: PathBuf, name: String }

impl Pc {
    fn new(cloud: &Arc<FakeCloud>, name: &str) -> Pc {
        let pc = Pc { home: Home::at(&temp(&format!("{name}-home")), BASE), cloud: cloud.clone(), root: temp(name), name: name.into() };
        sign_in(&pc.home, cloud.clone(), "fake:a@example.com", "macos").unwrap();
        pc
    }
    fn run(&self) -> Run<'_> {
        let c = self.home.load();
        Run { home: &self.home, http: self.cloud.clone(), token: self.home.token().unwrap(), user: c.user.unwrap().id, device: Device { id: format!("id-{}", self.name), name: self.name.clone() }, stop: None, app: app_header("test") }
    }
    fn api(&self) -> Api { self.home.api(self.cloud.clone(), "macos") }
    fn link(&self) -> Link { self.home.load().link("k").cloned().unwrap() }
    fn on(&self, join: Option<&str>) -> Link { turn_on(&self.home, &self.api(), "k", &self.root, "Notes", join).unwrap() }
    fn sync(&self) -> Result<(Done, Outcome)> { sync_folder(&self.run(), &self.link(), &|| false, &|_, _, _, _| {}) }
    fn edit(&self) -> Result<(Done, Outcome)> { sync_edit(&self.run(), &self.link(), &|| false, &|_, _, _, _| {}) }
    fn state(&self) -> SyncState { folder_state(&SyncState::Off, &self.sync()) }
    fn write(&self, p: &str, s: &str) { Dir(self.root.clone()).write(p, s.as_bytes()).unwrap() }
    fn files_raw(&self) -> BTreeMap<String, Vec<u8>> {
        let f = Dir(self.root.clone());
        f.list().unwrap().into_iter().filter(|l| engine::marked_folder(&l.path).is_none()).map(|l| (l.path.clone(), f.read(&l.path).unwrap())).collect()
    }
    fn files(&self) -> BTreeMap<String, String> {
        let f = Dir(self.root.clone());
        f.list().unwrap().into_iter().filter(|l| engine::marked_folder(&l.path).is_none()).map(|l| (l.path.clone(), String::from_utf8(f.read(&l.path).unwrap()).unwrap())).collect()
    }
}

fn synced(s: &SyncState) -> bool { matches!(s, SyncState::Synced { .. }) }

#[cfg(not(target_family = "wasm"))]
#[test]
fn native_upgrade_removes_configuration_for_each_host() {
    let data = temp("retired-config");
    let first = Home::at(&data, BASE);
    let second = Home::at(&data, "https://staging.api.fake.test");
    for home in [&first, &second] {
        home.save(&Config::default()).unwrap();
        home.set_token("test-session").unwrap();
    }
    let copied = data.join("cloud/twins.json");
    let note = data.join("untouched.md");
    let recovery = data.join("roots/recovery.json");
    std::fs::create_dir_all(recovery.parent().unwrap()).unwrap();
    for path in [&copied, &note, &recovery] { std::fs::write(path, b"keep content").unwrap(); }

    first.remove_native_configuration().unwrap();
    first.remove_native_configuration().unwrap();
    for home in [&first, &second] { assert!(!home.config_file().exists() && home.token().is_none()); }
    assert!(!copied.exists());
    for path in [&note, &recovery] { assert_eq!(std::fs::read(path).unwrap(), b"keep content"); }
    std::fs::remove_dir_all(&data).unwrap();
}

#[test]
fn signing_in_and_out_keeps_the_session_here() {
    let cloud = Arc::new(FakeCloud::new());
    let pc = Pc::new(&cloud, "Mac");
    let c = pc.home.load();
    assert_eq!(c.user.as_ref().unwrap().email, "a@example.com");
    assert!(!c.device_id.is_empty() && pc.home.token().is_some());
    assert_eq!(pc.api().me().unwrap().user.email, "a@example.com");
    pc.on(None);
    let token = pc.home.token().unwrap();
    sign_out(&pc.home, cloud.clone(), "macos").unwrap();
    assert!(pc.home.token().is_none() && pc.home.load().user.is_none() && pc.home.load().folders.is_empty());
    // The session ended at the service too.
    let gone = Api { http: cloud.clone(), base: BASE.into(), token: Some(token), app: "x".into() };
    assert!(matches!(gone.me(), Err(Error::Auth(_))));
}

/// Sign in with Apple: the same account as Google's for the same email; a sheet's answer missing the nonce is refused.
#[test]
fn signing_in_with_apple_keeps_the_session_here() {
    let cloud = Arc::new(FakeCloud::new());
    let home = Home::at(&temp("apple-home"), BASE);
    let a = Apple { identity_token: "fake:a@example.com".into(), authorization_code: "c".into(), nonce: String::new(), name: Some("A".into()) };
    assert!(sign_in_apple(&home, cloud.clone(), &a, "ios").is_err());
    assert!(home.token().is_none());
    let u = sign_in_apple(&home, cloud.clone(), &Apple { nonce: "n".into(), ..a }, "ios").unwrap();
    assert_eq!(u.email, "a@example.com");
    assert_eq!(home.load().user.unwrap().email, "a@example.com");
    assert_eq!(home.api(cloud.clone(), "ios").me().unwrap().user.email, "a@example.com");
}

#[test]
fn two_devices_offline_and_back() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    a.write("周报.md", "a1");
    a.write(".assets/图.png", "png");
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    b.on(Some(&lib));
    assert!(synced(&b.state()));
    assert_eq!(a.files(), b.files());
    // B edits offline: the folder says so, the edit waits on disk.
    b.write("新.md", "n");
    cloud.set_offline(true);
    let r = b.sync();
    assert_eq!(folder_state(&SyncState::Synced { at: 1 }, &r), SyncState::Offline);
    assert!(retry_at(&r.unwrap_err(), 0).is_some());
    cloud.set_offline(false);
    assert!(synced(&b.state()));
    assert!(synced(&a.state()));
    assert_eq!(a.files()["新.md"], "n");
    // Turning sync off keeps the files and forgets the library here.
    let l = turn_off(&b.home, "k").unwrap().unwrap();
    assert_eq!(l.library, lib);
    assert!(b.home.load().link("k").is_none() && !b.home.state_dir("k").exists() && b.root.join("新.md").exists());
}

#[test]
fn an_empty_folder_turned_on_joins_the_cloud_folder_of_its_name() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    a.write("周报.md", "a1");
    let lib = turn_on(&a.home, &a.api(), "k", &a.root, "Notes", None).unwrap().library;
    assert!(synced(&a.state()));
    // B has only Quiet's own `.quiet/` in an empty folder of that name: on joins A's, and brings its files.
    b.write(".quiet/format.json", "{}");
    let l = turn_on(&b.home, &b.api(), "k", &b.root, "Notes", None).unwrap();
    assert_eq!((l.library.as_str(), l.merge), (lib.as_str(), true));
    assert!(synced(&b.state()), "{:?}", b.state());
    assert_eq!(b.files()["周报.md"], "a1");
    assert_eq!(b.api().libraries().unwrap().len(), 1);
    // A folder with files of its own is uploaded as a folder of its own, even with the same name.
    let c = Pc::new(&cloud, "Air");
    c.write("别的.md", "c");
    assert_ne!(turn_on(&c.home, &c.api(), "k", &c.root, "Notes", None).unwrap().library, lib);
}

#[test]
fn turning_sync_off_and_on_again_joins_the_same_library() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "Mac");
    a.write("周报.md", "a1");
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    turn_off(&a.home, "k").unwrap();
    // Edited while off: on again, the folder goes back into its library, put together, no second one.
    a.write("周报.md", "a2");
    a.write("新.md", "n");
    let l = a.on(None);
    assert_eq!((l.library.as_str(), l.merge), (lib.as_str(), true));
    assert!(synced(&a.state()), "{:?}", a.state());
    assert_eq!(a.api().libraries().unwrap().len(), 1);
    assert_eq!(a.files()["周报.md"], "a2");
    // Once that library is gone from the cloud, on again makes a new one.
    turn_off(&a.home, "k").unwrap();
    a.api().remove(&lib).unwrap();
    assert_ne!(a.on(None).library, lib);
    // Signing out forgets what this device linked.
    turn_off(&a.home, "k").unwrap();
    assert!(!a.home.load().former.is_empty());
    sign_out(&a.home, cloud.clone(), "macos").unwrap();
    assert!(a.home.load().former.is_empty());
}

#[test]
fn both_changing_one_paragraph_leaves_a_record_not_a_copy() {
    let xml = |ps: &[&str]| format!("<title>t</title>\n{}", ps.iter().map(|p| format!("<p>{p}</p>\n")).collect::<String>());
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    a.write("周报.xml", &xml(&["one", "two"]));
    let lib = a.on(None).library;
    a.sync().unwrap();
    b.on(Some(&lib));
    b.sync().unwrap();
    a.write("周报.xml", &xml(&["one", "two (Mac)"]));
    b.write("周报.xml", &xml(&["one", "two (PC)"]));
    a.sync().unwrap();
    let (_, out) = b.sync().unwrap();
    assert_eq!(out.conflicts.len(), 1);
    assert_eq!(b.files().len(), 1, "no copy in the folder");
    assert_eq!(b.home.conflicts("k"), 1);
    let recs = conflict::load(&b.home.data, "k", "周报.xml");
    assert_eq!(recs[0].1.theirs_device, "Mac");
    assert!(b.files()["周报.xml"].contains("two (PC)"));
    // A takes B's version and is told its paragraph lost: a reversed record, by PC.
    a.sync().unwrap();
    assert_eq!(a.files(), b.files());
    assert_eq!(a.home.conflicts("k"), 1);
    let recs = conflict::load(&a.home.data, "k", "周报.xml");
    assert!(recs[0].1.reverse && recs[0].1.theirs_device == "PC", "{:?}", recs[0].1);
    // B picks 都保留: both paragraphs are in the file, B's record goes; A's reversed one, saying its
    // paragraph lost, has nothing left to say once A has the file with it, and goes too.
    let (f, c) = conflict::load(&b.home.data, "k", "周报.xml").remove(0);
    let both = conflict::apply(b.files()["周报.xml"].as_bytes(), &c, conflict::Pick::Both).unwrap();
    Dir(b.root.clone()).write("周报.xml", &both).unwrap();
    conflict::resolve(&f).unwrap();
    b.sync().unwrap();
    a.sync().unwrap();
    assert!(a.files()["周报.xml"].contains("two (Mac)") && a.files()["周报.xml"].contains("two (PC)"));
    assert_eq!((a.home.conflicts("k"), b.home.conflicts("k")), (0, 0));
    // 知道了 (B keeps its own): A's paragraph stays lost, and A is still told.
    a.write("周报.xml", &xml(&["one", "three (Mac)"]));
    b.write("周报.xml", &xml(&["one", "three (PC)"]));
    a.sync().unwrap();
    b.sync().unwrap();
    let (f, _) = conflict::load(&b.home.data, "k", "周报.xml").remove(0);
    conflict::resolve(&f).unwrap();
    a.sync().unwrap();
    b.sync().unwrap();
    let recs = conflict::load(&a.home.data, "k", "周报.xml");
    assert!(recs.len() == 1 && recs[0].1.reverse, "{recs:?}");
}

#[test]
fn a_first_sync_with_files_on_both_sides_asks() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    a.write("a.md", "from a");
    let lib = a.on(None).library;
    a.sync().unwrap();
    b.write("b.md", "from b");
    b.on(Some(&lib));
    let r = b.sync();
    assert_eq!(folder_state(&SyncState::Off, &r), SyncState::Attention(Reason::FirstChoice));
    assert_eq!(b.files().len(), 1, "nothing done before the person picks");
    b.home.update(|c| c.link_mut("k").unwrap().merge = true).unwrap();
    assert!(synced(&b.state()));
    a.sync().unwrap();
    assert_eq!(a.files(), b.files());
    assert_eq!(a.files().len(), 2);
}

#[test]
fn a_full_account_and_a_lapsed_sign_in_say_so() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "Mac");
    a.on(None);
    a.write("small.md", "fits");
    assert!(synced(&a.state()));
    cloud.set_quota(cloud.used(&a.home.token().unwrap()) + 10);
    a.write("large.md", &"x".repeat(5000));
    assert_eq!(a.state(), SyncState::Attention(Reason::QuotaFull));
    cloud.set_quota(api::QUOTA_BYTES);
    cloud.fail_next("unauthorized");
    let r = a.sync();
    assert_eq!(folder_state(&SyncState::Off, &r), SyncState::Attention(Reason::SignIn));
    assert_eq!(retry_at(&r.unwrap_err(), 0), None);
    assert!(synced(&a.state()));
    // Rate limited: tried again when the service says, the folder's state kept meanwhile.
    cloud.fail_next("rate_limited");
    let r = a.sync();
    let prev = SyncState::Synced { at: 5 };
    assert_eq!(folder_state(&prev, &r), prev);
    assert!(retry_at(&r.unwrap_err(), 0).unwrap() > now());
}

#[test]
fn a_small_first_upload_moves_file_by_file() {
    // Ten notes go up in one request; the progress still moves as its body goes out, files counted, bytes too.
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "Mac");
    for i in 0..10 { a.write(&format!("n{i}.md"), &"x".repeat(1000 + i)); }
    a.on(None);
    let seen = RefCell::new(vec![]);
    let r = sync_folder(&a.run(), &a.link(), &|| false, &|p, d, t, b| if p == Phase::FirstUpload { seen.borrow_mut().push((d, t, b)) });
    assert!(synced(&folder_state(&SyncState::Off, &r)));
    let s = seen.borrow();
    assert_eq!(s.first().map(|x| (x.0, x.1)), Some((0, 10)));
    assert_eq!(s.last().map(|x| x.0), Some(10));
    assert!(s.windows(2).all(|w| w[0].0 <= w[1].0 && w[0].2.unwrap().0 <= w[1].2.unwrap().0), "{s:?}");
    assert!(s.iter().filter(|x| x.0 > 0 && x.0 < 10).count() >= 3, "{s:?}");
}

#[test]
fn a_big_first_upload_goes_in_batches_and_pauses() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    for i in 0..120 { a.write(&format!("d{}/f{i:04}.md", i / 10), &format!("{i}")); }
    let lib = a.on(None).library;
    let seen = RefCell::new(vec![]);
    let stop = std::cell::Cell::new(false);
    let r = sync_folder(&a.run(), &a.link(), &|| stop.get(), &|p, d, t, _| { if p == Phase::FirstUpload { seen.borrow_mut().push((d, t)); if d >= 50 { stop.set(true) } } });
    assert_eq!(folder_state(&SyncState::Off, &r), SyncState::Paused { done: 50, total: 120 });
    // Steady, and moving within a batch too (its bytes going up), not only from one to the next.
    let steady = |s: &[(u64, u64)], total: u64| s.first() == Some(&(0, total)) && s.windows(2).all(|w| w[0].0 <= w[1].0) && s.iter().all(|x| x.1 == total) && s.iter().any(|x| x.0 > 0 && x.0 < 50);
    assert!(steady(&seen.borrow(), 120) && seen.borrow().contains(&(50, 120)), "{:?}", seen.borrow());
    // Resumed later: only what is left goes up, in batches.
    seen.borrow_mut().clear();
    let r = sync_folder(&a.run(), &a.link(), &|| false, &|p, d, t, _| if p == Phase::FirstUpload { seen.borrow_mut().push((d, t)) });
    assert!(synced(&folder_state(&SyncState::Off, &r)));
    assert!(steady(&seen.borrow(), 70) && seen.borrow().contains(&(50, 70)) && seen.borrow().last() == Some(&(70, 70)), "{:?}", seen.borrow());
    b.on(Some(&lib));
    b.sync().unwrap();
    assert_eq!(b.files().len(), 120);
}

#[test]
fn github_and_cloud_sync_do_not_mix() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "Mac");
    vfs::create_dir_all(a.home.data.join("sync/k")).unwrap();
    vfs::write(a.home.data.join("sync/k/github.json"), b"{}").unwrap();
    assert!(a.home.other_sync("k"));
    assert!(matches!(turn_on(&a.home, &a.api(), "k", &a.root, "Notes", None), Err(Error::Local(_))));
}

#[test]
fn names_and_addresses() {
    assert_eq!(host("https://staging.api.quiet.md"), "staging.api.quiet.md");
    assert_eq!(host("http://127.0.0.1:8787/"), "127.0.0.1_8787");
    assert_eq!(web_base("https://api.quiet.md"), "https://app.quiet.md");
    assert_eq!(web_base("https://staging.api.quiet.md"), "https://staging.app.quiet.md");
    assert_eq!(query("周 a/b?c"), "%E5%91%A8%20a/b%3Fc");
}

/// After an edit the head is taken to be where it was: one request when it
/// is, and nothing missed when it isn't (pushed or not).
#[test]
fn an_edit_assumes_the_head_and_is_corrected() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    a.write("x.md", "1");
    let lib = a.on(None).library;
    a.sync().unwrap();
    b.on(Some(&lib));
    b.sync().unwrap();
    a.write("x.md", "2");
    let n = cloud.requests().len();
    a.edit().unwrap();
    assert_eq!(cloud.requests()[n..].iter().map(|(_, p)| p.as_str()).collect::<Vec<_>>(), [format!("/v1/libraries/{lib}/commit")]);
    // B moved meanwhile, A has nothing to push: A still takes B's edit.
    b.sync().unwrap();
    b.write("y.md", "from b");
    b.edit().unwrap();
    assert_eq!(a.edit().unwrap().1.downloaded, ["y.md"]);
    // B moved, A pushes: refused, merged, pushed.
    b.write("z.md", "from b");
    b.edit().unwrap();
    a.write("w.md", "from a");
    let out = a.edit().unwrap().1;
    assert_eq!((out.downloaded, out.uploaded), (vec!["z.md".to_string()], vec!["w.md".to_string()]));
    b.sync().unwrap();
    assert_eq!(a.files(), b.files());
    assert_eq!(a.files().len(), 4);
}

/// The fake service seen through a network that drops on any request for one of `cut`, and
/// times out on a batch request asking for more than `slow` blobs (a slow link), noting which
/// blobs each batch request that went through asked for.
struct Flaky { cloud: Arc<FakeCloud>, cut: HashSet<String>, asked: std::sync::Mutex<Vec<Vec<String>>>, slow: usize }

impl Http for Flaky {
    fn send(&self, req: Request) -> Result<crate::remote::Response> {
        if req.url.ends_with("/v1/objects/batch") {
            let shas: api::Shas = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
            if shas.shas.iter().any(|s| self.cut.contains(s)) { return Err(Error::Offline("cut".into())) }
            if shas.shas.len() > self.slow { return Err(Error::Offline("timed out".into())) }
            self.asked.lock().unwrap().push(shas.shas);
        } else if self.cut.iter().any(|s| req.url.ends_with(&format!("/v1/objects/{s}"))) { return Err(Error::Offline("cut".into())) }
        self.cloud.send(req)
    }
}

/// A link too slow for a full batch answer inside a request's time (a phone stuck at 9%, 0.2.1):
/// the requests get smaller until they come, and the download finishes in one go.
#[test]
fn a_slow_link_gets_smaller_requests_and_finishes() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "iPhone"));
    let pic = |i: usize| { let mut v = vec![i as u8; 40 * 1024]; v[0] = 0x89; v[1] = (i >> 8) as u8; v };
    let f = Dir(a.root.clone());
    for i in 0..120 { f.write(&format!(".assets/p{i:03}.png"), &pic(i)).unwrap() }
    for i in 0..10 { a.write(&format!("文档{i:02}.md"), &format!("第 {i} 篇")) }
    let lib = a.on(None).library;
    assert!(synced(&a.state()), "{:?}", a.state());
    b.write(".quiet/format.json", "{}");
    b.home.update(|c| c.folders.push(Link { key: "k".into(), path: b.root.clone(), library: lib.clone(), merge: true, paused: false })).unwrap();
    let slow = Arc::new(Flaky { cloud: cloud.clone(), cut: HashSet::new(), asked: Default::default(), slow: 3 });
    let r = sync_folder(&Run { http: slow.clone(), ..b.run() }, &b.link(), &|| false, &|_, _, _, _| {});
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    assert_eq!(b.files_raw().keys().filter(|p| p.ends_with(".png")).count(), 120);
    let asked = slow.asked.lock().unwrap();
    assert!(!asked.is_empty() && asked.iter().all(|s| s.len() <= 3), "{}", asked.len());
}

#[test]
fn a_first_download_comes_a_batch_at_a_time_and_goes_on_after_a_cut() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "iPhone"));
    // Pictures of 40 KB (a batch and 50 more), documents, and one 40 MB file (chunked).
    let n = crate::remote::engine::BATCH_COUNT + 50;
    let pic = |i: usize| { let mut v = vec![i as u8; 40 * 1024]; v[0] = 0x89; v[1] = (i >> 8) as u8; v };
    let big: Vec<u8> = (0..40 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    let f = Dir(a.root.clone());
    for i in 0..n { f.write(&format!(".assets/p{i:03}.png"), &pic(i)).unwrap() }
    for i in 0..30 { a.write(&format!("文档{i:02}.md"), &format!("第 {i} 篇")) }
    f.write(".assets/录像.mov", &big).unwrap();
    let lib = a.on(None).library;
    assert!(synced(&a.state()), "{:?}", a.state());

    // The phone joins as the app does (into a folder Quiet made, put together on the first sync).
    b.write(".quiet/format.json", "{}");
    b.home.update(|c| c.folders.push(Link { key: "k".into(), path: b.root.clone(), library: lib.clone(), merge: true, paused: false })).unwrap();
    // The network goes when the second batch of pictures is asked for.
    let cut = (n - 50..n).map(|i| crate::remote::blob_sha(&pic(i))).collect();
    let flaky = Arc::new(Flaky { cloud: cloud.clone(), cut, asked: Default::default(), slow: usize::MAX });
    let run = |http: Arc<Flaky>| Run { http, ..b.run() };
    let seen = RefCell::new(vec![]);
    let r = sync_folder(&run(flaky.clone()), &b.link(), &|| false, &|p, d, t, _| if p == Phase::FirstDownload { seen.borrow_mut().push((d, t)) });
    // What came before is on disk, whole, and the folder says offline.
    assert_eq!(folder_state(&SyncState::Syncing { phase: Phase::FirstDownload, done: 0, total: 0, bytes: None }, &r), SyncState::Offline);
    let first = b.files_raw();
    let pics = first.keys().filter(|p| p.ends_with(".png")).count();
    assert!(pics > 0 && pics < n, "{pics} pictures after the cut; asked {:?}", flaky.asked.lock().unwrap().iter().map(|a| a.len()).collect::<Vec<_>>());
    for (p, bytes) in &first { if let Some(i) = p.strip_prefix(".assets/p").and_then(|n| n.strip_suffix(".png")) { assert_eq!(bytes, &pic(i.parse().unwrap())) } }
    // The pages come before the pictures (they sort after `.assets`), all of them.
    assert_eq!(first.keys().filter(|p| p.ends_with(".md")).count(), 30);
    assert_eq!(seen.borrow().first().map(|s| s.1), Some(n as u64 + 31), "{:?}", seen.borrow());
    // No request asks for more than one answer of the service's (`api::MAX_BATCH_BYTES`).
    assert!(flaky.asked.lock().unwrap().iter().all(|s| s.len() * 40 * 1024 <= api::MAX_BATCH_BYTES as usize));

    // Back online: it goes on, fetching nothing it already has.
    let had: HashSet<String> = first.iter().filter(|(p, _)| *p != ".quiet/format.json").map(|(_, b)| crate::remote::blob_sha(b)).collect();
    let again = Arc::new(Flaky { cloud: cloud.clone(), cut: HashSet::new(), asked: Default::default(), slow: usize::MAX });
    seen.borrow_mut().clear();
    let r = sync_folder(&run(again.clone()), &b.link(), &|| false, &|p, d, t, _| if p == Phase::FirstDownload { seen.borrow_mut().push((d, t)) });
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    assert!(again.asked.lock().unwrap().iter().flatten().all(|s| !had.contains(s)));
    assert_eq!(seen.borrow().last(), Some(&(n as u64 + 31, n as u64 + 31)));
    let all = b.files_raw();
    assert_eq!(all[".assets/录像.mov"], big);
    assert_eq!(all.keys().filter(|p| p.ends_with(".png")).count(), n);
    assert_eq!(all["文档07.md"], "第 7 篇".as_bytes());
    // Nothing half written left behind.
    assert!(!all.keys().any(|p| p.ends_with(".tmp")));
}

#[test]
fn an_export_writes_large_files_in_pieces() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "Mac");
    let big: Vec<u8> = (0..36 * 1024 * 1024u32).map(|i| (i % 253) as u8).collect();
    Dir(a.root.clone()).write(".assets/大.mov", &big).unwrap();
    a.write("a.md", "a");
    let lib = a.on(None).library;
    let r = a.sync().unwrap();
    assert!(r.1.uploaded.len() == 2, "{r:?}");
    let dest = temp("export");
    assert_eq!(download_to(&a.run(), &lib, None, &dest).unwrap(), 2);
    assert_eq!(vfs::read(dest.join(".assets/大.mov")).unwrap(), big);
    assert_eq!(vfs::read_to_string(dest.join("a.md")).unwrap(), "a");
}

/// A folder on disk whose `settle` fails from the `n`th on (the power going before the batch reached the disk).
struct Cut { dir: Dir, n: usize, calls: std::cell::Cell<usize> }

impl Folder for Cut {
    fn list(&self) -> Result<Vec<Local>> { self.dir.list() }
    fn read(&self, p: &str) -> Result<Vec<u8>> { self.dir.read(p) }
    fn write(&self, p: &str, b: &[u8]) -> Result<()> { self.dir.write(p, b) }
    fn remove(&self, p: &str) -> Result<()> { self.dir.remove(p) }
    fn exists(&self, p: &str) -> bool { self.dir.exists(p) }
    fn write_batched(&self, p: &str, b: &[u8]) -> Result<()> { self.dir.write_batched(p, b) }
    fn settle(&self, paths: &[String]) -> Result<()> {
        self.calls.set(self.calls.get() + 1);
        if self.calls.get() >= self.n { return Err(Error::Local("power cut".into())) }
        self.dir.settle(paths)
    }
}

#[test]
fn a_batch_cut_off_before_it_settled_comes_again_and_only_it() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "iPhone"));
    // Pictures: two batches.
    let n = crate::remote::engine::BATCH_COUNT + 50;
    let pic = |i: usize| { let mut v = vec![i as u8; 40 * 1024]; v[0] = 0x89; v[1] = (i >> 8) as u8; v };
    let f = Dir(a.root.clone());
    for i in 0..n { f.write(&format!(".assets/p{i:03}.png"), &pic(i)).unwrap() }
    let lib = a.on(None).library;
    assert!(synced(&a.state()), "{:?}", a.state());
    b.write(".quiet/format.json", "{}");
    b.home.update(|c| c.folders.push(Link { key: "k".into(), path: b.root.clone(), library: lib.clone(), merge: true, paused: false })).unwrap();
    let flaky = Arc::new(Flaky { cloud: cloud.clone(), cut: HashSet::new(), asked: Default::default(), slow: usize::MAX });
    let run = Run { http: flaky.clone(), ..b.run() };
    // The first batch settles; the second is written, and the power goes before it settles.
    let cut = Cut { dir: Dir(b.root.clone()), n: 2, calls: Default::default() };
    assert!(sync_in(&run, &b.link(), &cut, false, &|| false, &|_, _, _, _| {}).is_err());
    // The batch being written, and what the ones before it (settled) asked for.
    let writing = State::load(&b.home.state_dir("k")).unwrap().writing;
    let second: HashSet<String> = writing.iter().map(|p| crate::remote::blob_sha(&vfs::read(a.root.join(p)).unwrap())).collect();
    let first: HashSet<String> = flaky.asked.lock().unwrap().iter().flatten().filter(|s| !second.contains(*s)).cloned().collect();
    assert!(writing.len() > 1 && !first.is_empty(), "{} written, {} settled", writing.len(), first.len());
    // What the drive lost: one of that batch gone, one torn.
    let mut lost = writing.iter();
    let (gone, torn) = (lost.next().unwrap().clone(), lost.next().unwrap().clone());
    vfs::remove_file(b.root.join(&gone)).unwrap();
    vfs::write(b.root.join(&torn), b"\x89half").unwrap();

    flaky.asked.lock().unwrap().clear();
    let r = sync_in(&run, &b.link(), &Dir(b.root.clone()), false, &|| false, &|_, _, _, _| {});
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    let again: HashSet<String> = flaky.asked.lock().unwrap().iter().flatten().cloned().collect();
    // That batch comes again, whole; the one that settled doesn't.
    assert!(second.is_subset(&again), "the cut batch wasn't fetched again");
    assert!(first.is_disjoint(&again), "a settled batch was fetched again");
    assert!(State::load(&b.home.state_dir("k")).unwrap().writing.is_empty());
    let all = b.files_raw();
    for i in 0..n { assert_eq!(all[&format!(".assets/p{i:03}.png")], pic(i)) }
    assert!(!all.keys().any(|p| p.ends_with(".tmp")));
}

/// Signed out (everywhere) and in again, `on` connects a folder to the library it synced with,
/// not a new one of the same name: by its sync state here, else by the library id in its marker.
#[test]
fn signed_out_and_in_again_on_joins_the_folders_library() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "Mac");
    a.write(".quiet/format.json", "{\"format\":6,\"id\":\"lib-notes\"}");
    a.write("周报.md", "a1");
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    sign_out(&a.home, cloud.clone(), "macos").unwrap();
    sign_in(&a.home, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    a.write("周报.md", "a2");
    let l = a.on(None);
    assert_eq!((l.library.as_str(), l.merge), (lib.as_str(), true));
    assert!(synced(&a.state()));
    // Another copy of the folder, with files of its own and no sync state here: its marker says.
    let b = Pc::new(&cloud, "PC");
    b.write(".quiet/format.json", "{\"format\":6,\"id\":\"lib-notes\"}");
    b.write("别的.md", "b");
    assert_eq!(b.on(None).library, lib);
    assert!(synced(&b.state()));
    assert_eq!(b.files()["周报.md"], "a2");
    assert_eq!(a.api().libraries().unwrap().len(), 1);
    // Another library's marker: a folder of its own.
    let c = Pc::new(&cloud, "Air");
    c.write(".quiet/format.json", "{\"format\":6,\"id\":\"other\"}");
    c.write("别的.md", "c");
    assert_ne!(c.on(None).library, lib);
}

/// A folder kept inside another library and synced on its own: the pictures and attachments its
/// pages take from that library's asset folder (by an old absolute path, or relative to it) are in
/// its cloud copy as its own `.assets/<name>`, so another computer (or the web) has them; nothing
/// is added to it here, coming back down writes nothing, and the outer library is left as it was.
/// The cloud follows the outer file: changed, it goes up again; gone, it goes from the cloud.
#[test]
fn a_folder_inside_a_library_takes_its_borrowed_pictures_along() {
    let cloud = Arc::new(FakeCloud::new());
    let (mut a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    let outer = a.root.clone();
    Dir(outer.clone()).write(".quiet/format.json", b"{\"format\":6}").unwrap();
    for f in [".assets/a b.png", ".assets/unused.png", ".assets/files/u1/说明.pdf"] { Dir(outer.clone()).write(f, f.as_bytes()).unwrap() }
    a.root = outer.join("Han Meimei");
    a.write(".quiet/format.json", "{\"format\":6}");
    a.write("Signals & Clocks/Clock.md", "![](/Users/x/Documents/Quiet.md/.assets/a%20b.png)\n\n[说明](../../.assets/files/u1/说明.pdf)\n");
    let here = a.files();
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    b.on(Some(&lib));
    assert!(synced(&b.state()));
    let got = b.files();
    assert_eq!(got.get(".assets/a b.png").map(String::as_str), Some(".assets/a b.png"));
    assert_eq!(got.get(".assets/files/u1/说明.pdf").map(String::as_str), Some(".assets/files/u1/说明.pdf"));
    assert!(!got.contains_key(".assets/unused.png"));
    assert_eq!(got["Signals & Clocks/Clock.md"], here["Signals & Clocks/Clock.md"]);
    // Nothing was added here, and syncing again neither sends nor takes anything.
    let (_, out) = a.sync().unwrap();
    assert!(out.uploaded.is_empty() && out.downloaded.is_empty(), "{out:?}");
    assert_eq!(a.files(), here);
    // Changed in the outer library: the cloud follows, and still nothing lands here.
    Dir(outer.clone()).write(".assets/a b.png", b"redrawn").unwrap();
    assert!(synced(&a.state()) && synced(&b.state()));
    assert_eq!(b.files()[".assets/a b.png"], "redrawn");
    assert_eq!(a.files(), here);
    // Another computer edits a page: it comes down, the borrowed files stay where they are.
    b.write("Signals & Clocks/Clock.md", "![](/Users/x/Documents/Quiet.md/.assets/a%20b.png)\n\n[说明](../../.assets/files/u1/说明.pdf)\n\nmore\n");
    assert!(synced(&b.state()) && synced(&a.state()));
    assert!(a.files()["Signals & Clocks/Clock.md"].ends_with("more\n"));
    assert!(!a.root.join(".assets/a b.png").exists() && !a.root.join(".assets/files").exists());
    // Removed elsewhere while a page still names it: the outer file stays, and it goes up again
    // at this computer's next sync (the one after taking the removal; the next poll at most).
    vfs::remove_file(b.root.join(".assets/files/u1/说明.pdf")).unwrap();
    assert!(synced(&b.state()) && synced(&a.state()) && synced(&a.state()) && synced(&b.state()));
    assert!(outer.join(".assets/files/u1/说明.pdf").exists());
    assert!(b.files().contains_key(".assets/files/u1/说明.pdf"));
    // Gone from the outer library: gone from the cloud.
    vfs::remove_file(outer.join(".assets/a b.png")).unwrap();
    assert!(synced(&a.state()) && synced(&b.state()));
    assert!(!b.files().contains_key(".assets/a b.png"));
    assert!(outer.join(".assets/unused.png").exists());
}

/// A folder no library holds borrows nothing.
#[test]
fn a_folder_of_its_own_borrows_nothing() {
    let root = temp("own");
    Dir(root.clone()).write("n.md", b"![](/Users/x/Quiet.md/.assets/p.png)").unwrap();
    assert!(crate::store::Store::borrowed_assets_at(&root).unwrap().is_empty());
    assert!(!root.join(".assets").exists());
}

// ------------------------------------------------------------ live plans and pausing (0.2.4)

/// A first upload's plan follows the folder (a Windows report, 0.2.3: notes removed while it
/// went still counted in its 1,331): removed files drop out of the total, new ones are added,
/// one changed after it went up goes again as it is now; the bar never goes back.
#[test]
fn a_first_upload_follows_the_folder_as_it_changes() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Windows"), Pc::new(&cloud, "Mac"));
    for i in 0..150 { a.write(&format!("笔记{i:03}.md"), &format!("第 {i} 篇")) }
    let lib = a.on(None).library;
    let seen = RefCell::new(vec![]);
    let changed = std::cell::Cell::new(false);
    let r = sync_folder(&a.run(), &a.link(), &|| false, &|p, d, t, bytes| if p == Phase::FirstUpload {
        seen.borrow_mut().push((d, t, bytes));
        if d >= 50 && !changed.replace(true) {
            for i in 100..110 { vfs::remove_file(a.root.join(format!("笔记{i:03}.md"))).unwrap() }
            a.write("笔记000.md", "改过");
            for i in 0..5 { a.write(&format!("新{i}.md"), "新") }
        }
    });
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    let seen = seen.into_inner();
    assert_eq!(seen.first().map(|s| s.1), Some(150));
    assert_eq!(seen.last().map(|s| (s.0, s.1)), Some((145, 145)), "{seen:?}");
    let parts: Vec<f64> = seen.iter().filter_map(|(_, _, b)| b.map(|(x, y)| x as f64 / y.max(1) as f64)).collect();
    assert!(parts.windows(2).all(|w| w[1] >= w[0]), "{parts:?}");
    b.on(Some(&lib));
    assert!(synced(&b.state()));
    assert_eq!(a.files(), b.files());
    assert_eq!(b.files().get("笔记000.md").map(String::as_str), Some("改过"));
    assert!(!b.files().contains_key("笔记105.md") && b.files().contains_key("新4.md"));
}

/// The fake service through a network the person pauses in the middle of the `at`-th request to
/// a route ending in `route`; noting the blobs each upload carried.
struct Pausing { cloud: Arc<FakeCloud>, stop: Arc<std::sync::atomic::AtomicBool>, route: &'static str, at: usize, n: std::sync::atomic::AtomicUsize, uploaded: std::sync::Mutex<Vec<String>>, pressed: std::sync::Mutex<Option<std::time::Instant>> }

impl Pausing {
    fn new(cloud: &Arc<FakeCloud>, route: &'static str, at: usize) -> Arc<Pausing> {
        Arc::new(Pausing { cloud: cloud.clone(), stop: Arc::default(), route, at, n: Default::default(), uploaded: Default::default(), pressed: Default::default() })
    }
}

impl Http for Pausing {
    fn send(&self, req: Request) -> Result<crate::remote::Response> { self.cloud.send(req) }
    fn send_until(&self, req: Request, _sent: &dyn Fn(u64), stop: &Arc<std::sync::atomic::AtomicBool>) -> Result<crate::remote::Response> {
        use std::sync::atomic::Ordering::SeqCst;
        if req.url.ends_with(self.route) && self.n.fetch_add(1, SeqCst) == self.at { *self.pressed.lock().unwrap() = Some(std::time::Instant::now()); self.stop.store(true, SeqCst) }
        if stop.load(SeqCst) { return Err(Error::Offline(crate::remote::PAUSED.into())) }
        if req.url.ends_with("/v1/objects/upload") { self.uploaded.lock().unwrap().extend(api::decode_batch(req.body.as_deref().unwrap()).unwrap().into_iter().map(|(s, _, _)| s)) }
        self.cloud.send(req)
    }
}

/// Pause takes hold in the middle of a request (0.2.3 waited for the whole first upload to end):
/// paused where it was, and later (the app quit and opened again) it goes on, sending nothing again.
#[test]
fn pause_takes_hold_in_the_middle_of_an_upload_and_it_goes_on_from_there() {
    use std::sync::atomic::Ordering::SeqCst;
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Windows"), Pc::new(&cloud, "Mac"));
    for i in 0..150 { a.write(&format!("笔记{i:03}.md"), &format!("第 {i} 篇 {}", "字".repeat(200))) }
    let lib = a.on(None).library;
    let http = Pausing::new(&cloud, "/v1/objects/upload", 1);
    let stop = http.stop.clone();
    let r = sync_folder(&Run { http: http.clone(), stop: Some(stop.clone()), ..a.run() }, &a.link(), &|| stop.load(SeqCst), &|_, _, _, _| {});
    let t = http.pressed.lock().unwrap().expect("pressed");
    assert!(matches!(r, Ok((Done::Paused { done: 50, total: 150 }, _))), "{r:?}");
    assert_eq!(folder_state(&SyncState::Off, &r), SyncState::Paused { done: 50, total: 150 });
    assert!(t.elapsed() < std::time::Duration::from_secs(1));
    let before: HashSet<String> = http.uploaded.lock().unwrap().iter().cloned().collect();
    assert!(!before.is_empty());
    let again = Pausing::new(&cloud, "/v1/objects/upload", usize::MAX);
    let r = sync_folder(&Run { http: again.clone(), stop: Some(again.stop.clone()), ..a.run() }, &a.link(), &|| false, &|_, _, _, _| {});
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    assert!(again.uploaded.lock().unwrap().iter().all(|s| !before.contains(s)));
    b.on(Some(&lib));
    assert!(synced(&b.state()));
    assert_eq!(a.files(), b.files());
}

/// A first download pauses in the middle of a batch the same way, and goes on; a file made here
/// meanwhile is kept and goes up.
#[test]
fn pause_takes_hold_in_the_middle_of_a_download_and_nothing_made_meanwhile_is_lost() {
    use std::sync::atomic::Ordering::SeqCst;
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "iPhone"));
    let pic = |i: usize| { let mut v = vec![i as u8; 100 * 1024]; v[0] = 0x89; v[1] = (i >> 8) as u8; v };
    let f = Dir(a.root.clone());
    for i in 0..200 { f.write(&format!(".assets/p{i:03}.png"), &pic(i)).unwrap() }
    a.write("周报.md", "a");
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    b.write(".quiet/format.json", "{}");
    b.home.update(|c| c.folders.push(Link { key: "k".into(), path: b.root.clone(), library: lib.clone(), merge: true, paused: false })).unwrap();
    let http = Pausing::new(&cloud, "/v1/objects/batch", 1);
    let stop = http.stop.clone();
    let r = sync_folder(&Run { http: http.clone(), stop: Some(stop.clone()), ..b.run() }, &b.link(), &|| stop.load(SeqCst), &|_, _, _, _| {});
    assert!(matches!(r, Ok((Done::Paused { .. }, _))), "{r:?}");
    let pics = b.files_raw().keys().filter(|p| p.ends_with(".png")).count();
    assert!(pics < 200, "{pics}");
    b.write("路上写的.md", "新");
    let again = Pausing::new(&cloud, "/v1/objects/batch", usize::MAX);
    let r = sync_folder(&Run { http: again.clone(), stop: Some(again.stop.clone()), ..b.run() }, &b.link(), &|| false, &|_, _, _, _| {});
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    assert_eq!(b.files_raw().keys().filter(|p| p.ends_with(".png")).count(), 200);
    assert!(synced(&a.state()));
    assert_eq!(a.files_raw().get("路上写的.md").map(|b| b.as_slice()), Some("新".as_bytes()));
}

// ------------------------------------------------------------ several devices through a bad network

/// Seeded random numbers (xorshift), as the edit fuzzer's.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 { self.0 ^= self.0 >> 12; self.0 ^= self.0 << 25; self.0 ^= self.0 >> 27; self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) }
    fn below(&mut self, n: usize) -> usize { (self.next() % n.max(1) as u64) as usize }
}

/// The fake service through a bad network, faults drawn from a seed: a request lost before it
/// arrives, an answer lost after the service acted on it, a server error; and a pause pressed in
/// the middle of a request. `calm` turns the faults off.
struct Chaos { cloud: Arc<FakeCloud>, rng: std::sync::Mutex<Rng>, calm: std::sync::atomic::AtomicBool, stop: Arc<std::sync::atomic::AtomicBool> }

impl Http for Chaos {
    fn send(&self, req: Request) -> Result<crate::remote::Response> {
        use std::sync::atomic::Ordering::SeqCst;
        if !self.calm.load(SeqCst) {
            let roll = self.rng.lock().unwrap().below(100);
            match roll {
                0..4 => return Err(Error::Offline("lost on the way".into())),
                4..7 => { let _ = self.cloud.send(req); return Err(Error::Offline("answer lost".into())) }
                7..9 => return Ok(crate::remote::Response { status: 500, headers: vec![], body: br#"{"error":{"code":"internal","message":"chaos"}}"#.to_vec() }),
                9..11 => { self.stop.store(true, SeqCst); return Err(Error::Offline(crate::remote::PAUSED.into())) }
                _ => {}
            }
        }
        self.cloud.send(req)
    }
    fn send_until(&self, req: Request, _sent: &dyn Fn(u64), stop: &Arc<std::sync::atomic::AtomicBool>) -> Result<crate::remote::Response> {
        if stop.load(std::sync::atomic::Ordering::SeqCst) { return Err(Error::Offline(crate::remote::PAUSED.into())) }
        self.send(req)
    }
}

fn seeds() -> u64 { std::env::var("FDL_FUZZ_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(4) }

/// Three devices edit, remove, move and add files and pictures, sync through a bad network and
/// get paused in the middle of requests; once the network is good they all hold the same files,
/// and what each wrote last is there. `FDL_FUZZ_SEEDS` sets how many seeds (4 by default).
#[test]
fn devices_converge_through_a_bad_network() {
    use std::sync::atomic::Ordering::SeqCst;
    for seed in 1..=seeds() {
        let cloud = Arc::new(FakeCloud::new());
        let pcs = [Pc::new(&cloud, "Mac"), Pc::new(&cloud, "Windows"), Pc::new(&cloud, "iPhone")];
        let nets: Vec<Arc<Chaos>> = (0..3).map(|i| Arc::new(Chaos { cloud: cloud.clone(), rng: std::sync::Mutex::new(Rng(seed * 7919 + i)), calm: Default::default(), stop: Arc::default() })).collect();
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        for i in 0..60 { pcs[0].write(&format!("初始{i:02}.md"), &format!("{seed}-{i}")) }
        let lib = pcs[0].on(None).library;
        assert!(synced(&pcs[0].state()), "seed {seed}");
        // They joined to put their folders together with it (as a phone or the web does).
        for p in &pcs[1..] { p.on(Some(&lib)); p.home.update(|c| if let Some(l) = c.link_mut("k") { l.merge = true }).unwrap(); }
        let sync = |i: usize| {
            let net = &nets[i];
            let run = Run { http: net.clone(), stop: Some(net.stop.clone()), ..pcs[i].run() };
            let r = sync_folder(&run, &pcs[i].link(), &|| net.stop.load(SeqCst), &|_, _, _, _| {});
            // Paused: the person goes on later.
            if matches!(r, Ok((Done::Paused { .. }, _))) { net.stop.store(false, SeqCst) }
            r
        };
        for step in 0..80 {
            let i = rng.below(3);
            let p = &pcs[i];
            let names: Vec<String> = p.files_raw().into_keys().filter(|n| !n.starts_with('.')).collect();
            match rng.below(10) {
                0 | 1 => p.write(&format!("新{step}-{i}.md"), &format!("{seed} {step}")),
                2 | 3 if !names.is_empty() => { let n = &names[rng.below(names.len())]; p.write(n, &format!("改 {seed} {step} {i}")) }
                4 if !names.is_empty() => { let n = &names[rng.below(names.len())]; let _ = vfs::remove_file(p.root.join(n)); }
                5 if !names.is_empty() => { let n = &names[rng.below(names.len())]; let _ = vfs::rename(p.root.join(n), p.root.join(format!("移{step}-{n}"))); }
                6 => Dir(p.root.clone()).write(&format!(".assets/图{step}.png"), &[0x89, step as u8, i as u8, rng.below(256) as u8]).unwrap(),
                _ => { let _ = sync(i); }
            }
        }
        for n in &nets { n.calm.store(true, SeqCst); n.stop.store(false, SeqCst) }
        for (i, p) in pcs.iter().enumerate() { p.write(&format!("最后-{i}.md"), &format!("{seed} last {i}")) }
        for _ in 0..4 { for i in 0..3 { let r = sync(i); assert!(r.is_ok(), "seed {seed}: {r:?}"); } }
        let all = |p: &Pc| p.files_raw().into_iter().filter(|(n, _)| !n.starts_with(".quiet/")).collect::<BTreeMap<_, _>>();
        let first = all(&pcs[0]);
        for p in &pcs[1..] { assert_eq!(all(p), first, "seed {seed}: {} differs from Mac", p.name) }
        for i in 0..3 { assert_eq!(first.get(&format!("最后-{i}.md")), Some(&format!("{seed} last {i}").into_bytes()), "seed {seed}") }
    }
}

/// Signing in with an email code: asked for, a wrong one refused, the right one keeps the session; codes typed full-width or pasted with spaces read the same.
#[test]
fn signing_in_with_an_email_code_keeps_the_session_here() {
    let cloud = Arc::new(FakeCloud::new());
    let home = Home::at(&temp("email-home"), BASE);
    let sent = home.api(cloud.clone(), "macos").email_start("e@example.com").unwrap();
    assert_eq!((sent.resend_after, sent.expires_in), (60, 600));
    assert!(matches!(sign_in_email(&home, cloud.clone(), "e@example.com", "000000", "macos"), Err(Error::Auth(m)) if m == api::EMAIL_CODE_WRONG));
    assert!(home.token().is_none());
    assert_eq!(clean_code("１２３ ４５６"), "123456");
    assert_eq!(clean_code(" 123-456\n"), "123456");
    let u = sign_in_email(&home, cloud.clone(), "E@example.com", &clean_code("１２３４５６"), "macos").unwrap();
    assert_eq!(u.email, "e@example.com");
    assert_eq!(home.api(cloud.clone(), "macos").me().unwrap().user.email, "e@example.com");
}

/// An Obsidian vault synced as a folder: the pictures its notes show from `attachments/` (not
/// `.assets/`) go up with them, and on the other computer the note shows them, by a relative link
/// and by `![[…]]` across the vault (its `.obsidian/app.json` came along, the rest of `.obsidian/`
/// did not); a PDF and `.markdown` too, never `node_modules/` nor what no page shows.
#[test]
fn a_vaults_attachments_folder_comes_along_and_its_notes_show_the_pictures() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    let png: Vec<u8> = [b"\x89PNG\r\n\x1a\n".as_slice(), &[0u8, 1, 2, 255, 254]].concat();
    a.write(".obsidian/app.json", r#"{"attachmentFolderPath":"attachments"}"#);
    a.write(".obsidian/workspace.json", "{}");
    a.write(".obsidian/plugins/p/main.js", "x");
    a.write("Notes/Page.md", "# Page\n\n![](../attachments/a%20b.png)\n\n![[shot.png]]\n");
    Dir(a.root.clone()).write("attachments/a b.png", &png).unwrap();
    Dir(a.root.clone()).write("attachments/shot.png", &png[..6]).unwrap();
    a.write("attachments/paper.pdf", "%PDF-1.4");
    a.write("Notes/old.markdown", "old");
    a.write("node_modules/x/logo.png", "no");
    a.write("tools/run.sh", "no");
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    b.on(Some(&lib));
    assert!(synced(&b.state()), "{:?}", b.state());
    let got = b.files_raw();
    assert_eq!(got["attachments/a b.png"], png);
    assert_eq!(got["attachments/shot.png"], png[..6]);
    for p in ["attachments/paper.pdf", "Notes/old.markdown", ".obsidian/app.json", "Notes/Page.md"] { assert!(got.contains_key(p), "{p}: {:?}", got.keys()) }
    for p in [".obsidian/workspace.json", ".obsidian/plugins/p/main.js", "node_modules/x/logo.png", "tools/run.sh"] { assert!(!got.contains_key(p), "{p}") }
    // The note on B: both pictures are files there.
    let mut s = crate::store::Store::open_at(b.root.clone()).unwrap();
    let page = s.list().into_iter().find(|e| e.meta.rel == "Notes/Page.md").expect("listed").id;
    let srcs = s.load(&page).unwrap().asset_sources();
    assert_eq!(srcs.len(), 2, "{srcs:?}");
    for src in &srcs { assert!(crate::paths::resolve(src, &b.root.join("Notes")).is_file(), "{src} shows on B"); }
    // A picture added to the vault later goes the same way.
    drop(s);
    a.write("attachments/new.webp", "webp");
    assert!(synced(&a.state()) && synced(&b.state()));
    assert_eq!(b.files_raw()["attachments/new.webp"], b"webp");
}

/// An empty folder (made in the app, or emptied there) is a folder on the other device too, and
/// one removed goes there too; a folder made empty by removing the last page stays, a hidden or
/// a dependency folder never goes. Nothing is written into the folder for it.
#[test]
fn empty_folders_sync_and_go() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Web"), Pc::new(&cloud, "CLI"));
    a.write("周报.md", "a");
    for d in ["空", "项目/子文件夹", ".hidden", "node_modules"] { vfs::create_dir_all(a.root.join(d)).unwrap() }
    a.write("项目/.DS_Store", "finder");
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    b.on(Some(&lib));
    assert!(synced(&b.state()), "{:?}", b.state());
    for d in ["空", "项目/子文件夹"] { assert!(b.root.join(d).is_dir(), "{d} came") }
    for d in [".hidden", "node_modules"] { assert!(!b.root.join(d).exists(), "{d} stayed") }
    // No file for it, on either side.
    assert!(!b.root.join("空").join(engine::FOLDER_MARK).exists() && !a.root.join("空").join(engine::FOLDER_MARK).exists());
    assert_eq!(vfs::read_dir(b.root.join("空")).unwrap().count(), 0);
    // A page put in it: the page comes, the folder stays.
    a.write("空/页.md", "p");
    assert!(synced(&a.state()) && synced(&b.state()));
    assert_eq!(b.files()["空/页.md"], "p");
    // The page deleted, the folder kept (emptied here): still a folder there.
    vfs::remove_file(a.root.join("空/页.md")).unwrap();
    assert!(synced(&a.state()) && synced(&b.state()));
    assert!(b.root.join("空").is_dir() && !b.root.join("空/页.md").exists());
    // The folder deleted: gone there too, its litter with it.
    vfs::write(b.root.join("空/.DS_Store"), "finder").unwrap();
    vfs::remove_dir_all(a.root.join("空")).unwrap();
    assert!(synced(&a.state()) && synced(&b.state()));
    assert!(!b.root.join("空").exists());
    // Made on the other side, back the other way.
    vfs::create_dir_all(b.root.join("新文件夹")).unwrap();
    assert!(synced(&b.state()) && synced(&a.state()));
    assert!(a.root.join("新文件夹").is_dir());
    // A folder with a page in it removed as a whole: nothing left behind.
    vfs::remove_dir_all(a.root.join("项目")).unwrap();
    assert!(synced(&a.state()) && synced(&b.state()));
    assert!(!b.root.join("项目").exists());
}

/// The fake service, noting how many requests to `route` are under way at once (each held a
/// moment, as the service holds them) and every request's route in the order they ended; the
/// `fail`-th request to `route` is dropped.
struct Crowd { cloud: Arc<FakeCloud>, route: &'static str, fail: usize, n: std::sync::atomic::AtomicUsize, now: std::sync::atomic::AtomicUsize, most: std::sync::atomic::AtomicUsize, log: std::sync::Mutex<Vec<String>> }

impl Crowd {
    fn new(cloud: &Arc<FakeCloud>, route: &'static str, fail: usize) -> Arc<Crowd> {
        Arc::new(Crowd { cloud: cloud.clone(), route, fail, n: Default::default(), now: Default::default(), most: Default::default(), log: Default::default() })
    }
    fn most(&self) -> usize { self.most.load(std::sync::atomic::Ordering::SeqCst) }
    fn log(&self) -> Vec<String> { self.log.lock().unwrap().clone() }
}

impl Http for Crowd {
    fn send(&self, req: Request) -> Result<crate::remote::Response> {
        use std::sync::atomic::Ordering::SeqCst;
        let route = req.url.rsplit_once("/v1/").map_or(req.url.clone(), |(_, r)| r.to_string());
        if req.url.ends_with(self.route) {
            let k = self.n.fetch_add(1, SeqCst) + 1;
            self.most.fetch_max(self.now.fetch_add(1, SeqCst) + 1, SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(30));
            self.now.fetch_sub(1, SeqCst);
            if k == self.fail { return Err(Error::Offline("dropped".into())) }
        }
        let r = self.cloud.send(req);
        self.log.lock().unwrap().push(route);
        r
    }
}

/// A first upload's requests go several at a time (on the service each is a Worker of its own,
/// whose storage writes go six at a time: one after another, 1000 notes took a minute), the
/// commit only once all of them are in; the progress still only moves on, to the end.
#[test]
fn a_first_upload_sends_several_requests_at_a_time_and_the_commit_last() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    // 45 files of 900 KB: a dozen requests of about 4 MB.
    for i in 0..45 { a.write(&format!("n{i:02}.md"), &format!("{i:02}").repeat(450 * 1024)); }
    let lib = a.on(None).library;
    let crowd = Crowd::new(&cloud, "/v1/objects/upload", 0);
    let seen = RefCell::new(vec![]);
    let r = sync_folder(&Run { http: crowd.clone(), ..a.run() }, &a.link(), &|| false, &|p, d, t, b| if p == Phase::FirstUpload { seen.borrow_mut().push((d, t, b.unwrap().0)) });
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    let ups = crowd.log().iter().filter(|r| r.as_str() == "objects/upload").count();
    assert!(ups >= 8, "{ups} upload requests");
    assert!(crowd.most() > 1 && crowd.most() <= super::super::client::UPLOAD_PARALLEL, "{} at once", crowd.most());
    let log = crowd.log();
    let commit = log.iter().rposition(|r| r.ends_with("/commit")).expect("a commit");
    assert!(log.iter().rposition(|r| r == "objects/upload").unwrap() < commit, "{log:?}");
    let s = seen.borrow();
    assert!(s.windows(2).all(|w| w[0].0 <= w[1].0 && w[0].2 <= w[1].2), "{s:?}");
    assert_eq!(s.last().map(|x| (x.0, x.1)), Some((45, 45)));
    b.on(Some(&lib));
    assert!(synced(&b.state()));
    assert_eq!(b.files(), a.files());
}

/// One of a first upload's requests dropped: the others under way end, none is started after it,
/// the head doesn't move; the next sync sends only what didn't get there and finishes.
#[test]
fn a_dropped_request_ends_a_first_upload_and_the_next_sync_finishes_it() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    for i in 0..45 { a.write(&format!("n{i:02}.md"), &format!("{i:02}").repeat(450 * 1024)); }
    let lib = a.on(None).library;
    let crowd = Crowd::new(&cloud, "/v1/objects/upload", 3);
    let r = sync_folder(&Run { http: crowd.clone(), ..a.run() }, &a.link(), &|| false, &|_, _, _, _| {});
    assert!(matches!(r, Err(Error::Offline(_))), "{r:?}");
    let log = crowd.log();
    assert!(!log.iter().any(|r| r.ends_with("/commit")), "{log:?}");
    let sent = log.iter().filter(|r| r.as_str() == "objects/upload").count();
    assert!(sent < 12, "{sent} requests after the dropped one");
    let again = Crowd::new(&cloud, "/v1/objects/upload", 0);
    let r = sync_folder(&Run { http: again.clone(), ..a.run() }, &a.link(), &|| false, &|_, _, _, _| {});
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    assert!(again.log().iter().filter(|r| r.as_str() == "objects/upload").count() < 12 + 1 - sent.min(12));
    b.on(Some(&lib));
    assert!(synced(&b.state()));
    assert_eq!(b.files(), a.files());
}

/// A computer's first download asks for its batch eight requests at a time (four on a phone).
#[test]
fn a_first_download_asks_several_requests_at_a_time() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "iPhone"));
    let pic = |i: usize| { let mut v = vec![i as u8; 100 * 1024]; v[0] = 0x89; v[1] = (i >> 8) as u8; v };
    let f = Dir(a.root.clone());
    for i in 0..300 { f.write(&format!(".assets/p{i:03}.png"), &pic(i)).unwrap() }
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    b.write(".quiet/format.json", "{}");
    b.home.update(|c| c.folders.push(Link { key: "k".into(), path: b.root.clone(), library: lib.clone(), merge: true, paused: false })).unwrap();
    let crowd = Crowd::new(&cloud, "/v1/objects/batch", 0);
    let r = sync_folder(&Run { http: crowd.clone(), ..b.run() }, &b.link(), &|| false, &|_, _, _, _| {});
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    assert_eq!(b.files_raw().keys().filter(|p| p.ends_with(".png")).count(), 300);
    let most = crowd.most();
    assert!(most > 4.min(super::super::client::PARALLEL - 1) && most <= super::super::client::PARALLEL, "{most} at once");
}

/// A first download's next batch is fetched while the one before is written (`prefetch`), and
/// that answer is the one used: every file asked for once, none twice; one of its requests
/// dropped, the batch still comes whole.
#[test]
fn a_first_download_fetches_the_next_batch_meanwhile_and_asks_for_nothing_twice() {
    struct Asked { cloud: Arc<FakeCloud>, shas: std::sync::Mutex<Vec<String>>, drop: usize, n: std::sync::atomic::AtomicUsize }
    impl Http for Asked {
        fn send(&self, req: Request) -> Result<crate::remote::Response> {
            if req.url.ends_with("/v1/objects/batch") {
                let k = self.n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                if k == self.drop { return Err(Error::Offline("dropped".into())) }
                let v: serde_json::Value = serde_json::from_slice(req.body.as_deref().unwrap_or_default()).unwrap();
                self.shas.lock().unwrap().extend(v["shas"].as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()));
            }
            self.cloud.send(req)
        }
    }
    for drop in [0, super::super::client::PARALLEL + 2] {
        let cloud = Arc::new(FakeCloud::new());
        let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "iPhone"));
        let n = crate::remote::engine::BATCH_COUNT * 2 + 40;
        let f = Dir(a.root.clone());
        for i in 0..n { f.write(&format!("n{i:04}.md"), format!("第 {i} 篇").as_bytes()).unwrap() }
        let lib = a.on(None).library;
        assert!(synced(&a.state()));
        b.write(".quiet/format.json", "{}");
        b.home.update(|c| c.folders.push(Link { key: "k".into(), path: b.root.clone(), library: lib.clone(), merge: true, paused: false })).unwrap();
        let asked = Arc::new(Asked { cloud: cloud.clone(), shas: Default::default(), drop, n: Default::default() });
        let r = sync_folder(&Run { http: asked.clone(), ..b.run() }, &b.link(), &|| false, &|_, _, _, _| {});
        assert!(synced(&folder_state(&SyncState::Off, &r)), "drop {drop}: {r:?}");
        assert_eq!(b.files_raw().keys().filter(|p| p.ends_with(".md")).count(), n, "drop {drop}");
        let shas = asked.shas.lock().unwrap().clone();
        let once: std::collections::HashSet<_> = shas.iter().collect();
        assert_eq!(once.len(), shas.len(), "drop {drop}: asked for some twice");
        assert!(shas.len() >= n, "drop {drop}: {} asked", shas.len());
    }
}

/// A first upload of many files keeps each one's base for later merges (written without pushing
/// each through the drive's cache): two devices editing different paragraphs of one merge.
#[test]
fn a_big_first_upload_keeps_the_bases_merges_need() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    for i in 0..40 { a.write(&format!("n{i:02}.md"), &format!("# 第 {i} 篇\n\n第一段\n\n第二段\n")); }
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    let bases = a.home.state_dir("k").join("base");
    for (p, text) in a.files() { assert!(bases.join(crate::remote::blob_sha(text.as_bytes())).fs_is_file(), "no base for {p}") }
    b.on(Some(&lib));
    assert!(synced(&b.state()));
    a.write("n07.md", "# 第 7 篇\n\n第一段，Mac 改的\n\n第二段\n");
    b.write("n07.md", "# 第 7 篇\n\n第一段\n\n第二段，PC 改的\n");
    assert!(synced(&b.state()));
    assert!(synced(&a.state()));
    assert_eq!(a.files()["n07.md"], "# 第 7 篇\n\n第一段，Mac 改的\n\n第二段，PC 改的\n");
}
