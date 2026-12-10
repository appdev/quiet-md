//! 瀑布流, a folder page's third view beside 宫格 and 列表: the folder's pictures, each at its
//! column's width and its own shape (`layout.rs`), less those a document shows (its own, not
//! the folder's). Its subfolders and pages sit apart above, in one row of tiles; 显示子文件夹里的图片
//! lays the pictures under the subfolders out too. A folder of pictures alone is a folder too
//! (`fdl_core::layout::scan`), shown in the sidebar and opened here.
//!
//! The pictures are listed off the window's thread (`scan.rs`) and decoded at the size a
//! column shows them through the documents' picture cache (`editor::image::picture`): decoded
//! as they come into view, let go a while after they leave it. Only the cards in and near
//! the scrolled view are built each frame, so a folder of thousands scrolls like a short one.
//!
//! Every card rides a spring to its place (`sidebar_drag::Spring`): when the 大小 or 间距
//! slider moves, the window narrows or a file comes in, the cards slide and resize to their new
//! places instead of jumping, the card at the top of the view holding still. A picture opens
//! in the viewer (`viewer.rs`) by growing out of its card, and shrinks back into it.
//!
//! Each folder's view and settings are this computer's (`folder-views.json` beside the app's
//! settings); a folder never set opens as 瀑布流 when it holds mostly pictures (`AUTO`).

mod layout;
mod scan;
mod viewer;

pub(crate) use scan::Pic;
use crate::app::Workspace;
use crate::design::{self, color, shadow};
use crate::folder_page::{PageSort, SortDir};
use crate::settings::tr;
use crate::sidebar_drag::Spring;
use crate::store::Entry;
use gpui::{prelude::FluentBuilder, *};
use layout::Layout;
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use web_time::Instant;

/// A folder never given a view opens as 瀑布流 when it holds at least this many pictures and
/// they are at least this share of what it lists besides its folders. `None` turns it off.
const AUTO: Option<(usize, f32)> = Some((4, 0.5));

/// The 大小 slider: a column this wide at its left end and at its right.
const SIZE: (f32, f32) = (120., 420.);
const SIZE_DEFAULT: f32 = 0.4;
/// The 间距 slider: no gap at its left end, this much at its right.
const GAP_MAX: f32 = 24.;
const GAP_DEFAULT: f32 = 1. / 3.;
/// A card's corners: `rounded-md` under the design's base radius, as a picture in a page is near.
const RADIUS: f32 = design::R - 4.;
/// Documents, 数据库 and 画板 among the pictures: the 宫格's card, 5:6.
/// Built beyond the view above and below, by viewport heights: a fast flick finds cards
/// already there, and a card about to come into view is already decoding.
const AHEAD: f32 = 0.75;
/// Ahead of the way the page last scrolled, more: those cards decode before they show.
const AHEAD_LEAD: f32 = 1.5;
const AHEAD_TRAIL: f32 = 0.5;
/// A picture comes in over this long, from its few blurred pixels (`image::tiny`) or colour.
const FADE: f32 = 0.28;
/// The page's sides and top, as the 宫格's.
const SIDE: f32 = 24.;
const TOP: f32 = 16.;
/// A subfolder above a 瀑布流: the 宫格's folder card at this size (its 5:6), with this much room
/// above it in the row for its papers to rise into.
/// The 宫格's folder card's shape, a little smaller.
const TILE: (f32, f32) = (164., 196.);
const TILE_ROOM: f32 = 14.;
/// Below the tiles, inside the row (which clips): their shadow's reach.
const TILE_SHADOW: f32 = 30.;
/// 显示's labels before the sliders and the subfolder switch.
const LABEL_W: f32 = 72.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageView { Grid, List, Masonry, Table }
impl PageView {
    fn key(self) -> &'static str { match self { Self::Grid => "grid", Self::List => "list", Self::Masonry => "masonry", Self::Table => "table" } }
    fn of(key: &str) -> Option<Self> { match key { "grid" => Some(Self::Grid), "list" => Some(Self::List), "masonry" => Some(Self::Masonry), "table" => Some(Self::Table), _ => None } }
    pub(crate) fn icon(self) -> &'static str { match self { Self::Grid => "view-grid", Self::List => "view-list", Self::Masonry => "view-masonry", Self::Table => "doc-table" } }
}

/// A folder's view and its 瀑布流 settings as kept on disk; what is unset is the default.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Look {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    view: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    gap: Option<f32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    deep: bool,
    /// 表格 (文件夹表): its views, as `folder::views_json` writes them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    table: Option<String>,
}
impl Look {
    fn size(&self) -> f32 { self.size.unwrap_or(SIZE_DEFAULT).clamp(0., 1.) }
    fn gap(&self) -> f32 { self.gap.unwrap_or(GAP_DEFAULT).clamp(0., 1.) }
    fn column(&self) -> f32 { SIZE.0 + (SIZE.1 - SIZE.0) * self.size() }
    fn spacing(&self) -> f32 { (GAP_MAX * self.gap()).round() }
}

/// A folder's pictures as last read, and whether a read is under way.
struct Scan { pics: Option<Rc<Vec<Pic>>>, stamp: Option<std::time::SystemTime>, reading: bool, checked: Instant }

/// A card: a page of `entries` or a picture of the listing, by its place there.
#[derive(Clone, Copy)]
enum Kind { Pic(usize) }
#[derive(Clone)]
struct Card { key: SharedString, kind: Kind, ratio: f32 }
/// The cards in order and the pictures among them (indices into the listing), for the viewer.
struct Cards { list: Vec<Card>, pics: Rc<Vec<usize>> }

#[derive(Default)]
struct Motion {
    folder: Option<String>,
    cards: Option<(u64, Rc<Cards>)>,
    layout: Option<(u64, Rc<Layout>)>,
    /// The layout's places by card, for the next change to start from.
    targets: HashMap<SharedString, [f32; 4]>,
    springs: HashMap<SharedString, Spring<4>>,
    last: Option<Instant>,
    /// Each card's box in the window last frame: where the viewer grows from and shrinks to.
    shown: HashMap<SharedString, Bounds<Pixels>>,
    /// The column width pictures are decoded for (`rung`), and the one before it, drawn while
    /// the new size decodes; held while a slider is.
    decode: (f32, f32),
    /// The width the layout was last made for.
    width: f32,
    /// The view's top last frame, and which way it last moved (1 down, -1 up): the cards
    /// ahead that way decode first.
    top: f32,
    heading: f32,
    /// Each picture's lean under the pointer.
    hovers: HashMap<SharedString, Lean>,
    /// When the view last scrolled: pictures passing under a still pointer don't lean in.
    scrolled: Option<Instant>,
}

/// Under the pointer a picture leans in: it grows inside its card by `HOVER_ZOOM`, the card itself
/// staying put (no rise, no deeper shadow), so it covers nothing at any spacing. In over `HOVER_IN`,
/// out over `HOVER_OUT`, eased out and done on time: a spring's long slow tail drew the picture a
/// fraction of a pixel larger each frame, and its detail shimmered as it settled. Grown, it is drawn
/// from a decode half again as large, so the detail is sampled down, never up.
const HOVER_IN: f32 = 0.3;
const HOVER_OUT: f32 = 0.2;
const HOVER_ZOOM: f32 = 0.04;

/// A lean on its way from `from` to `to` (0 or 1) since `at`, eased out over `dur` seconds.
#[derive(Clone, Copy)]
struct Lean { from: f32, to: f32, at: Instant, dur: f32 }
impl Lean {
    fn t(&self, now: Instant) -> f32 { (now.duration_since(self.at).as_secs_f32() / self.dur).min(1.) }
    fn value(&self, now: Instant) -> f32 { self.from + (self.to - self.from) * (1. - (1. - self.t(now)).powi(4)) }
    fn done(&self, now: Instant) -> bool { self.t(now) >= 1. }
}
/// How long after the view stops scrolling the picture under the pointer counts as hovered.
const HOVER_STILL: std::time::Duration = std::time::Duration::from_millis(150);
/// How long the pointer rests on a picture before it decodes at the viewer's size.
const DWELL: std::time::Duration = std::time::Duration::from_millis(120);

/// Which slider the pointer holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Held { Size, Gap }

pub(crate) struct Masonry {
    pub(crate) scroll: ScrollHandle,
    /// The subfolder row's sideways scroll.
    subs_scroll: ScrollHandle,
    bar: Rc<design::ScrollBar>,
    looks: RefCell<Option<HashMap<String, Look>>>,
    scans: RefCell<HashMap<(PathBuf, bool), Scan>>,
    motion: RefCell<Motion>,
    pub(crate) viewer: RefCell<Option<viewer::Viewer>>,
    held: Cell<Option<Held>>,
    /// The picture under the pointer (its place in the listing): decoded ahead at the viewer's size.
    hover: Cell<Option<(usize, Instant)>>,
    /// Last frame: the card area's top left in the window, and how far it starts below the
    /// scrolled content's top (the subfolders above it).
    origin: Rc<Cell<Point<Pixels>>>,
    above: Rc<Cell<f32>>,
    /// The content area's left edge in the window, where the viewer's glass begins.
    pub(super) left: Rc<Cell<f32>>,
}

impl Default for Masonry {
    fn default() -> Self {
        Masonry { scroll: ScrollHandle::new(), subs_scroll: ScrollHandle::new(), bar: Rc::new(design::ScrollBar::corners(crate::app::HEADER_H, design::scroll::WINDOW_R)), looks: Default::default(), scans: Default::default(),
            motion: Default::default(), viewer: Default::default(), held: Cell::new(None), hover: Cell::new(None), origin: Default::default(), above: Default::default(), left: Default::default() }
    }
}

fn looks_path() -> PathBuf { crate::store::Store::settings_dir().join("folder-views.json") }

/// Decode pictures for columns this wide: a few steps apart, so the 大小 slider and a window
/// being resized decode again now and then, not every frame.
fn rung(col_w: f32) -> f32 { [160., 240., 320., 480., 640.].into_iter().find(|r| *r >= col_w).unwrap_or(col_w.ceil()) }

/// A picture's long edge to decode at `col` wide.
fn decode_long(col: f32, ratio: f32) -> f32 { col.max(layout::card_h(col, ratio)) }

impl Masonry {
    fn with_looks<T>(&self, f: impl FnOnce(&mut HashMap<String, Look>) -> T) -> T {
        let mut l = self.looks.borrow_mut();
        f(l.get_or_insert_with(|| std::fs::read(looks_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()))
    }
    /// Folder page `folder`'s 表格 views, as kept.
    pub(crate) fn table_views(&self, folder: &str) -> Option<String> { self.look(folder).table }
    pub(crate) fn set_table_views(&self, folder: &str, json: &str) { self.set_look(folder, true, |l| l.table = Some(json.to_string())) }
    fn look(&self, folder: &str) -> Look { self.with_looks(|l| l.get(folder).cloned().unwrap_or_default()) }
    fn set_look(&self, folder: &str, save: bool, f: impl FnOnce(&mut Look)) {
        self.with_looks(|l| {
            f(l.entry(folder.to_string()).or_default());
            if save && let Ok(b) = serde_json::to_vec_pretty(l) {
                let (path, tmp) = (looks_path(), looks_path().with_extension("json.tmp"));
                if let Err(e) = std::fs::write(&tmp, b).and_then(|_| std::fs::rename(&tmp, &path)) { eprintln!("无法保存文件夹视图：{e}"); }
            }
        })
    }
}

impl Workspace {
    /// The folder of pictures behind folder page `folder`: a folder's own, or a top-level folder's.
    fn picture_dir(&self, folder: &str) -> Option<PathBuf> {
        match crate::shared_store::top_of_row(folder) { Some(k) => self.store.top_path(k), None => self.store.folder_dir(Some(folder)) }
    }

    /// The pictures in `dir` (`deep`: and under it), sorted by name: read in the background the
    /// first time and again when the folder changes; `None` until the first read is in.
    fn pictures(&self, dir: &std::path::Path, deep: bool, cx: &mut Context<Self>) -> Option<Rc<Vec<Pic>>> {
        let key = (dir.to_path_buf(), deep);
        let mut scans = self.folder_page.masonry.scans.borrow_mut();
        let now = Instant::now();
        let s = scans.entry(key.clone()).or_insert_with(|| Scan { pics: None, stamp: None, reading: false, checked: now }); // the first read is due on `pics` (an Instant before the page opened panics on the web)
        // asked of the disk at most every 2 s (every 15 s for a whole tree, whose folders' times aren't watched)
        let due = s.checked.elapsed() >= std::time::Duration::from_secs(if deep { 15 } else { 2 });
        if !s.reading && (s.pics.is_none() || due) {
            s.checked = now;
            let stamp = std::fs::metadata(dir).and_then(|m| m.modified()).ok();
            if s.pics.is_none() || stamp != s.stamp || deep {
                s.reading = true;
                let dir = key.0.clone();
                // a document's pictures are its own, not the folder's
                let used = self.store.pictures_used_under(&dir);
                let read = cx.background_executor().spawn(async move {
                    let _s = crate::devtools::span("masonry-scan");
                    let mut pics = scan::scan(&dir, deep);
                    pics.retain(|p| !used.contains(&*p.path));
                    pics.sort_by(|a, b| scan::natural(&a.name, &b.name));
                    pics
                });
                cx.spawn(async move |this, cx| {
                    let pics = read.await;
                    let _ = this.update(cx, |w, cx| {
                        let mut scans = w.folder_page.masonry.scans.borrow_mut();
                        if let Some(s) = scans.get_mut(&key) {
                            s.reading = false;
                            let same = s.pics.as_ref().is_some_and(|old| old.len() == pics.len() && old.iter().zip(&pics).all(|(a, b)| a.path == b.path && (a.w, a.h, a.modified) == (b.w, b.h, b.modified)));
                            if !same { s.pics = Some(Rc::new(pics)); }
                            s.stamp = stamp;
                        }
                        drop(scans);
                        cx.notify();
                    });
                }).detach();
            }
        }
        s.pics.clone()
    }

    /// How folder page `folder` shows what it lists: as last picked there, else 瀑布流 for a
    /// folder of pictures (`AUTO`), else the 宫格 or 列表 picked last anywhere. `None` while
    /// that depends on a listing still being read.
    pub(crate) fn page_view(&self, folder: &str, entries: &[Entry], cx: &mut Context<Self>) -> Option<PageView> {
        let fallback = if self.folder_page.grid { PageView::Grid } else { PageView::List };
        if let Some(v) = self.folder_page.masonry.look(folder).view.as_deref().and_then(PageView::of) { return Some(v) }
        let Some((least, share)) = AUTO else { return Some(fallback) };
        let Some(dir) = self.picture_dir(folder) else { return Some(fallback) };
        let pics = self.pictures(&dir, false, cx)?.len();
        let docs = entries.iter().filter(|e| !is_subfolder(e)).count();
        Some(if pics >= least && pics as f32 >= share * (pics + docs) as f32 { PageView::Masonry } else { fallback })
    }

    /// The view picked in 显示 for folder page `folder`; 宫格 and 列表 are also what folders
    /// never set open in.
    pub(crate) fn set_page_view(&mut self, folder: &str, v: PageView) {
        self.folder_page.masonry.set_look(folder, true, |l| l.view = Some(v.key().into()));
        // 宫格 and 列表 are also what folders never set open in; 瀑布流 and 表格 are a folder's own
        if matches!(v, PageView::Grid | PageView::List) { self.folder_page.grid = v == PageView::Grid; self.save_page_view(); }
    }

    /// The folder page's cards, as they are now: the pages of `entries` that aren't folders and
    /// the pictures, in the page's order.
    fn masonry_cards(&self, entries: &Rc<Vec<Entry>>, pics: &Rc<Vec<Pic>>) -> Rc<Cards> {
        use std::hash::{Hash, Hasher};
        let order = self.folder_page.order();
        let mut h = rustc_hash::FxHasher::default();
        (Rc::as_ptr(entries) as usize, Rc::as_ptr(pics) as usize, order.field as u8, order.dir == SortDir::Asc).hash(&mut h);
        let stamp = h.finish();
        let mut m = self.folder_page.masonry.motion.borrow_mut();
        if let Some((s, c)) = &m.cards && *s == stamp { return c.clone() }
        let mut list: Vec<(Card, &str, u64)> = vec![];
        for (i, p) in pics.iter().enumerate() {
            let time = if order.field == PageSort::Created { p.created } else { p.modified };
            list.push((Card { key: p.path.to_string_lossy().into_owned().into(), kind: Kind::Pic(i), ratio: p.ratio() }, p.name.as_str(), time));
        }
        // 手动排序: by name
        let asc = |o: std::cmp::Ordering| if order.dir == SortDir::Asc { o } else { o.reverse() };
        match order.field {
            PageSort::Manual => list.sort_by(|a, b| scan::natural(a.1, b.1)),
            PageSort::Title => list.sort_by(|a, b| asc(scan::natural(a.1, b.1))),
            _ => list.sort_by(|a, b| asc(a.2.cmp(&b.2))),
        }
        let list: Vec<Card> = list.into_iter().map(|(c, ..)| c).collect();
        let pics = Rc::new(list.iter().map(|c| match c.kind { Kind::Pic(i) => i }).collect());
        let cards = Rc::new(Cards { list, pics });
        m.cards = Some((stamp, cards.clone()));
        cards
    }

    /// Folder page `folder` as a 瀑布流. `None` while its pictures are first read.
    pub(crate) fn render_masonry(&self, folder: &str, entries: &Rc<Vec<Entry>>, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mz = &self.folder_page.masonry;
        let look = mz.look(folder);
        let dir = self.picture_dir(folder);
        let pics = match &dir { Some(d) => self.pictures(d, look.deep, cx)?, None => Rc::new(vec![]) };
        let cards = self.masonry_cards(entries, &pics);
        // the row above the pictures: the subfolders (unless hidden), then the pages
        let subs: Vec<&Entry> = entries.iter().filter(|e| is_subfolder(e)).chain(entries.iter().filter(|e| !is_subfolder(e))).collect();
        if cards.list.is_empty() && subs.is_empty() {
            return Some(crate::trash::empty_state("illus/empty-list.svg", tr("这个文件夹还是空的", "This folder is empty")).into_any_element());
        }
        let main_w = f32::from(window.viewport_size().width) - if self.sidebar_open { self.sidebar_w(window) } else { 0. };
        let width = (main_w - SIDE * 2.).max(1.);
        let (target, gap) = (look.column(), look.spacing());
        let mut m = mz.motion.borrow_mut();
        if m.folder.as_deref() != Some(folder) { *m = Motion { folder: Some(folder.to_string()), cards: m.cards.take(), ..Default::default() }; }
        // ---- layout, and the springs that carry each card to its place
        let stamp = { use std::hash::{Hash, Hasher}; let mut h = rustc_hash::FxHasher::default(); (Rc::as_ptr(&cards) as usize, width.to_bits(), target.to_bits(), gap.to_bits()).hash(&mut h); h.finish() };
        let changed = m.layout.as_ref().is_none_or(|(s, _)| *s != stamp);
        let had = m.layout.is_some();
        if changed {
            let ratios: Vec<f32> = cards.list.iter().map(|c| c.ratio).collect();
            m.layout = Some((stamp, Rc::new(layout::layout(&ratios, width, target, gap))));
        }
        let lay = m.layout.as_ref().map(|(_, l)| l.clone()).unwrap_or_else(|| Rc::new(layout::layout(&[], width, target, gap)));
        let vp = mz.scroll.bounds();
        let view_h = if vp.size.height > px(0.) { f32::from(vp.size.height) } else { f32::from(window.viewport_size().height) };
        let offset = mz.scroll.offset();
        let mut top = -f32::from(offset.y) - mz.above.get();
        let mut shift = 0.;
        if changed {
            // the card at the top of the view stays where it is; the page scrolls under it
            if had && top > 0. && let Some((i, old)) = cards.list.iter().enumerate().find_map(|(i, c)| m.targets.get(&c.key).filter(|r| r[1] + r[3] > top).map(|r| (i, *r))) {
                shift = lay.rects[i][1] - old[1];
                if shift != 0. { mz.scroll.set_offset(point(offset.x, offset.y - px(shift))); top += shift; }
            }
            if shift != 0. { for s in m.springs.values_mut() { s.p[1] += shift; } }
        }
        // The window resized: the cards go to their places at once, as the 宫格's do; the springs
        // chasing a width that moves every frame would lag and overshoot it. (A slider, a
        // new picture or a column more still carries them.)
        let resized = changed && had && m.width != width;
        m.width = width;
        let old_targets = if changed { std::mem::replace(&mut m.targets, cards.list.iter().zip(&lay.rects).map(|(c, r)| (c.key.clone(), *r)).collect()) } else { HashMap::new() };
        let now = Instant::now();
        let dt = m.last.map_or(0., |t| now.duration_since(t).as_secs_f32()).min(1. / 30.);
        m.last = Some(now);
        if (top - m.top).abs() > 0.5 { m.heading = (top - m.top).signum(); m.scrolled = Some(now); }
        m.top = top;
        let (before, after) = match m.heading { h if h > 0. => (AHEAD_TRAIL, AHEAD_LEAD), h if h < 0. => (AHEAD_LEAD, AHEAD_TRAIL), _ => (AHEAD, AHEAD) };
        let (lo, hi) = (top - view_h * before, top + view_h * (1. + after));
        let meets = |r: &[f32; 4]| r[1] + r[3] >= lo && r[1] <= hi;
        let mut moving = false;
        let mut seen = std::collections::HashSet::new();
        let mut shown: Vec<(usize, [f32; 4])> = vec![];
        for (i, (c, t)) in cards.list.iter().zip(&lay.rects).enumerate() {
            let near = meets(t) || m.springs.get(&c.key).is_some_and(|s| meets(&s.p));
            if !near { continue }
            // a card coming into view as the layout changes starts from where it was, if that was near
            let start = old_targets.get(&c.key).map(|r| [r[0], r[1] + shift, r[2], r[3]]).filter(|r| (r[1] - t[1]).abs() < view_h * 1.5).unwrap_or(*t);
            let s = m.springs.entry(c.key.clone()).or_insert_with(|| Spring::new(start));
            s.target = *t;
            if resized { s.p = *t; s.v = [0.; 4]; }
            moving |= s.step(dt);
            seen.insert(c.key.clone());
            shown.push((i, s.p));
        }
        m.springs.retain(|k, _| seen.contains(k));
        // ---- decoding: more decoders while this shows, those on screen first (nearest the
        // middle), then those coming
        crate::editor::image::boost_decoders();
        let mid = top + view_h / 2.;
        // the viewer's picture and its neighbours before all, then the one under the pointer
        // the picture the pointer rests on (not one passing under it as the view scrolls): it leans
        // in, and after `DWELL` it decodes at the viewer's size
        let still = m.scrolled.is_none_or(|t| now.duration_since(t) > HOVER_STILL);
        let resting = mz.hover.get().filter(|_| still);
        let dwelt = resting.filter(|(_, at)| now.duration_since(*at) >= DWELL).map(|(pi, _)| pi);
        if (resting.is_some() && dwelt.is_none()) || (mz.hover.get().is_some() && !still) { window.request_animation_frame(); }
        let first: Vec<std::sync::Arc<std::path::Path>> = match mz.viewer.borrow().as_ref() {
            Some(v) => v.near().into_iter().map(|p| p.path.clone()).collect(),
            None => dwelt.and_then(|pi| pics.get(pi)).map(|p| p.path.clone()).into_iter().collect(),
        };
        let mut ranks: HashMap<_, u32> = shown.iter().map(|(i, p)| {
            let Kind::Pic(pi) = cards.list[*i].kind;
            let d = (p[1] + p[3] / 2. - mid).abs();
            let on = p[1] + p[3] >= top && p[1] <= top + view_h;
            (pics[pi].path.clone(), 4 + d as u32 + if on { 0 } else { 1 << 20 })
        }).collect();
        for (r, p) in first.into_iter().enumerate() { ranks.insert(p, r as u32); }
        crate::editor::image::rank_pictures(ranks);
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width) - mz.left.get(), f32::from(vp.height));
        // ---- decode size: held while a slider is; the last size drawn while the next decodes
        let held = mz.held.get().is_some();
        let want = rung(lay.col_w);
        if m.decode.0 == 0. { m.decode = (want, want); }
        else if !held && !moving && m.decode.0 != want { m.decode = (want, m.decode.0); }
        let (dec, dec_prev) = m.decode;
        // ---- cards
        let origin = mz.origin.get();
        if mz.viewer.borrow().as_ref().is_some_and(|v| v.ended) { *mz.viewer.borrow_mut() = None; }
        let hidden = mz.viewer.borrow().as_ref().and_then(|v| v.hides());
        let mut boxes = HashMap::new();
        let mut els: Vec<AnyElement> = Vec::with_capacity(shown.len());
        let mut fading = false;
        for (i, p) in shown {
            let c = &cards.list[i];
            let [x, y, w, h] = p;
            boxes.insert(c.key.clone(), Bounds::new(point(origin.x + px(x), origin.y + px(y)), size(px(w), px(h))));
            if hidden.as_ref() == Some(&c.key) { continue }
            let place = div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h));
            els.push(match c.kind {
                Kind::Pic(pi) => {
                    let pic = &pics[pi];
                    let (path, path2, ratio) = (pic.path.clone(), pic.path.clone(), pic.ratio());
                    let (key, folder) = (c.key.clone(), folder.to_string());
                    let (all, order) = (pics.clone(), cards.pics.clone());
                    // Until it decodes: its last decode a few pixels a side, stretched soft as a blur
                    // (or its colour); then it comes in over it. Once in, the card has no fill: the
                    // picture's edge pixels are sampled half transparent, and a dark picture's mean
                    // colour showed through them as a black rim.
                    let tiny = crate::editor::image::tiny(&path);
                    let t = crate::editor::image::picture_ready(&path, decode_long(dec, ratio), cx).map_or(0., |r| (now.duration_since(r).as_secs_f32() / FADE).min(1.));
                    if t < 1. { fading = true; }
                    let shown_a = 1. - (1. - t) * (1. - t);
                    // under the pointer: in slowly, out quickly, from wherever it is
                    let on = resting.is_some_and(|(h, _)| h == pi) && hidden.is_none();
                    let f = m.hovers.entry(c.key.clone()).or_insert(Lean { from: 0., to: 0., at: now, dur: HOVER_OUT });
                    if (f.to == 1.) != on { *f = Lean { from: f.value(now), to: if on { 1. } else { 0. }, at: now, dur: if on { HOVER_IN } else { HOVER_OUT } }; }
                    if !f.done(now) { fading = true; }
                    let hz = f.value(now);
                    let zoom = 1. + HOVER_ZOOM * hz;
                    let zoomed = hz > 0. && shown_a >= 1.;
                    let (path3, long) = (pic.path.clone(), decode_long(dec, ratio));
                    place.id(("masonry-pic", i)).rounded(px(RADIUS)).when(t < 1., |d| d.bg(tiny.as_ref().map_or(color::muted(), |t| t.1))).shadow(shadow::frame()).cursor_pointer()
                        .children(tiny.filter(|_| t < 1.).map(|(im, _)| img(ImageSource::Render(im)).absolute().inset_0().size_full().rounded(px(RADIUS)).object_fit(ObjectFit::Cover)))
                        // grown, the picture is painted past the card's box and clipped to its round corners
                        .when(zoomed, |d| d.child(canvas(|_, _, _| {}, move |b, _, window, cx| {
                            let Some(im) = crate::editor::image::board_picture(&path3, long * 1.5, window, cx).or_else(|| crate::editor::image::board_picture(&path3, long, window, cx)) else { return };
                            let fit = ObjectFit::Cover.get_bounds(b, im.size(0));
                            let (w, h) = (fit.size.width * zoom, fit.size.height * zoom);
                            let c = fit.center();
                            let _ = window.paint_image(b, Bounds::new(point(c.x - w / 2., c.y - h / 2.), size(w, h)), Corners::all(px(RADIUS)), im, 0, false);
                        }).absolute().inset_0()))
                        .child(crate::editor::image::picture_eager(&path, decode_long(dec, ratio)).absolute().inset_0().size_full().rounded(px(RADIUS)).object_fit(ObjectFit::Cover).opacity(if zoomed { 0. } else { shown_a })
                            .when(dec_prev != dec, |im| im.with_loading(move || crate::editor::image::picture_eager(&path2, decode_long(dec_prev, ratio)).size_full().rounded(px(RADIUS)).object_fit(ObjectFit::Cover).into_any_element())))
                        // under the pointer, it decodes at the viewer's size, so it opens sharp
                        .when(dwelt == Some(pi), |d| d.child(crate::editor::image::picture_eager(&pic.path, viewer::shown_long(pic, vw, vh)).absolute().size_0().opacity(0.)))
                        .on_hover(cx.listener(move |w, on: &bool, _, cx| {
                            let h = &w.folder_page.masonry.hover;
                            if *on { h.set(Some((pi, Instant::now()))); cx.notify(); } else if h.get().is_some_and(|(p, _)| p == pi) { h.set(None); cx.notify(); }
                        }))
                        .on_click(cx.listener(move |w, _, window, cx| {
                            let Some(at) = order.iter().position(|o| *o == pi) else { return };
                            let from = w.folder_page.masonry.motion.borrow().shown.get(&key).copied();
                            w.open_picture(&folder, all.clone(), order.clone(), at, from, window, cx);
                        }))
                        .into_any_element()
                }
            });
        }
        m.hovers.retain(|_, f| f.to != 0. || !f.done(now));
        m.shown = boxes;
        drop(m);
        if moving || fading { window.request_animation_frame(); }
        // ---- the page: subfolders, then the cards
        let (origin_rec, above_rec, scroll) = (mz.origin.clone(), mz.above.clone(), mz.scroll.clone());
        let area = div().relative().w(px(lay.width)).h(px(lay.height)).flex_none()
            .child(canvas(move |b, _, _| origin_rec.set(b.origin), |_, _, _, _| {}).absolute().inset_0())
            .children(els);
        let strip = (!subs.is_empty()).then(|| self.subfolder_strip(&subs, main_w, cx));
        let content = div().id("masonry").size_full().overflow_y_scroll().track_scroll(&mz.scroll)
            .child(div().flex().flex_col().px(px(SIDE)).pt(px(crate::app::HEADER_H + TOP)).pb(px(48.))
                .children(strip.map(|s| div().flex_none().mt(px(-TILE_ROOM.min(TOP))).pb(px(gap.max(12.) + 4.)).mb(px(6. - TILE_SHADOW)).child(s)))
                .child(div().relative().child(canvas(move |b, _, _| {
                    // how far below the content's top the cards begin (the scroll offset taken out)
                    let top = f32::from(b.origin.y - scroll.bounds().origin.y - scroll.offset().y);
                    above_rec.set(top.max(0.));
                }, |_, _, _, _| {}).absolute().top_0().left_0().size(px(1.))).child(area))
                // no pictures here: the row above holds all there is
                // as the other empty states draw it (`trash::empty_state`), with a line on what it shows
                .when(cards.list.is_empty(), |d| d.child(div().pt(px(if subs.is_empty() { 120. } else { 56. })).flex().flex_col().items_center()
                    .child(img(crate::trash::illus_for("illus/empty-pictures.svg")).size(px(120.)))
                    .child(div().mt(px(16.)).text_size(px(13.)).line_height(px(20.)).text_color(crate::theme::Theme::text_caption()).child(tr("这个文件夹里没有图片", "No pictures in this folder")))
                    .child(div().text_size(px(12.)).line_height(px(18.)).text_color(color::muted_foreground()).child(tr("图片瀑布流只排列图片", "Masonry shows pictures only"))))));
        let left = mz.left.clone();
        Some(div().relative().flex_1().min_h_0().flex().flex_col().child(canvas(move |b, _, _| left.set(f32::from(b.left())), |_, _, _, _| {}).absolute().inset_0()).child(content).child(mz.bar.render(&mz.scroll))
            .children(self.render_viewer(window, cx)).into_any_element())
    }

    /// The subfolders above a 瀑布流, one row however many there are, scrolled sideways: the
    /// 宫格's folder and page cards a size down. Built in a one-row list so the
    /// folder cards get the window and the workspace mutably, as the 宫格's do.
    fn subfolder_strip(&self, subs: &[&Entry], view_w: f32, cx: &mut Context<Self>) -> AnyElement {
        let subs: Rc<Vec<Entry>> = Rc::new(subs.iter().map(|e| (*e).clone()).collect());
        // tiles: room above the cards for their papers rising on hover, as the 宫格's list keeps
        let h = TILE_ROOM + TILE.1 + TILE_SHADOW;
        let scroll = self.folder_page.masonry.subs_scroll.clone();
        // how far it runs past the page, estimated (the row's own measure is a frame late)
        let off = -f32::from(scroll.offset().x);
        let max = (subs.len() as f32 * (TILE.0 + 16.) - 16. + 2. * SIDE - view_w).max(0.);
        // the row fades out at an edge with more beyond it
        let fade = |left: bool| {
            let (bg, clear) = (color::background(), { let mut c = color::background(); c.a = 0.; c });
            div().absolute().top_0().bottom_0().w(px(SIDE + 24.)).when(left, |d| d.left_0()).when(!left, |d| d.right_0())
                .bg(linear_gradient(if left { 90. } else { 270. }, linear_color_stop(bg, 0.3), linear_color_stop(clear, 1.)))
        };
        let list = uniform_list("masonry-subs", 1, cx.processor(move |w, _range: std::ops::Range<usize>, window, cx| {
            vec![w.subfolder_row(&subs, view_w, &scroll, window, cx)]
        })).h(px(h)).w_full();
        div().relative().mx(px(-SIDE)).h(px(h)).child(list)
            .when(off > 1., |d| d.child(fade(true)))
            .when(max - off > 1., |d| d.child(fade(false)))
            .into_any_element()
    }

    /// 横向虚拟化子文件夹/文档卡片行：只渲染视口内及左右各 2 张缓冲卡片，
    /// 避免单目录文档数超过缩略图 LRU 上限（128）时每帧全量重算导致主线程卡死。
    fn subfolder_row(&mut self, subs: &[Entry], view_w: f32, scroll: &ScrollHandle, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        const GAP: f32 = 16.;
        const BUFFER: usize = 2;
        let step = TILE.0 + GAP;
        let total = subs.len();
        let off = (-f32::from(scroll.offset().x)).max(0.);
        let first = (((off - SIDE).max(0.) / step).floor() as usize).saturating_sub(BUFFER).min(total);
        let last = (((off + view_w.max(TILE.0)) / step).ceil() as usize + BUFFER).min(total);
        let left_w = first as f32 * step;
        let right_w = if last < total {
            (total - last) as f32 * step - GAP
        } else {
            0.
        };
        let mut row = div().flex().flex_none().px(px(SIDE)).pt(px(TILE_ROOM)).pb(px(TILE_SHADOW));
        if left_w > 0. {
            row = row.child(div().flex_none().w(px(left_w)).h(px(TILE.1)));
        }
        for (idx, e) in subs[first..last].iter().enumerate() {
            let abs = first + idx;
            let mut slot = div().flex_none().w(px(TILE.0)).h(px(TILE.1));
            if abs + 1 < total {
                slot = slot.mr(px(GAP));
            }
            let card = if is_subfolder(e) {
                self.render_folder_card_named(e, TILE.0, TILE.1, window, cx)
            } else {
                self.render_doc_card_with(e, TILE.1, false, cx)
            };
            row = row.child(slot.child(card));
        }
        if right_w > 0. {
            row = row.child(div().flex_none().w(px(right_w)).h(px(TILE.1)));
        }
        div().id("masonry-subs-row").w_full().overflow_x_scroll().restrict_scroll_to_axis().track_scroll(scroll).child(row).into_any_element()
    }

    /// The first `n` pictures of folder `id` by name and how many it holds, for its card.
    pub(crate) fn folder_cover(&self, id: &str, n: usize, cx: &mut Context<Self>) -> (Vec<std::sync::Arc<std::path::Path>>, usize) {
        let Some(pics) = self.picture_dir(id).and_then(|d| self.pictures(&d, false, cx)) else { return (vec![], 0) };
        (pics.iter().take(n).map(|p| p.path.clone()).collect(), pics.len())
    }

    /// 显示's 瀑布流 settings, under its views: 大小 and 间距 with their values (a double click resets one), 显示子文件夹里的图片, and 恢复默认.
    pub(crate) fn masonry_menu_rows(&self, folder: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = self.folder_page.masonry.look(folder);
        let g = design::geo();
        // labels where the menu rows' are, in a column as wide as the longest
        let row = |label: &'static str| div().h(px(g.menu_row_h)).pl(px(g.menu_row_px + 4.)).pr(px(g.menu_row_px)).flex().items_center().gap(px(12.))
            .child(div().w(px(LABEL_W)).flex_none().text_size(px(g.text)).text_color(color::foreground()).child(label));
        let slider = |held: Held, id: &'static str, value: f32, cx: &mut Context<Self>| {
            const THUMB: f32 = design::control::SLIDER_THUMB;
            let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
            let (b1, b2, b3) = (bounds.clone(), bounds.clone(), bounds);
            let (f1, f2) = (folder.to_string(), folder.to_string());
            let set = move |w: &mut Workspace, folder: &str, x: Pixels, b: Bounds<Pixels>| {
                let t = ((f32::from(x - b.left()) - THUMB / 2.) / (f32::from(b.size.width) - THUMB).max(1.)).clamp(0., 1.);
                w.folder_page.masonry.set_look(folder, false, |l| match held { Held::Size => l.size = Some(t), Held::Gap => l.gap = Some(t) });
            };
            let set2 = set;
            let me = cx.entity().downgrade();
            // the drag follows the pointer anywhere in the window, not only over the track
            div().id(id).relative().flex_1().py(px(2.)).child(design::Slider::new((id, 0usize), value))
                .child(canvas(move |b, _, _| b1.set(b), move |_, _, window, _| {
                    let (me, b3, f2) = (me.clone(), b3.clone(), f2.clone());
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase != DispatchPhase::Bubble || ev.pressed_button != Some(MouseButton::Left) { return }
                        let _ = me.update(cx, |w, cx| if w.folder_page.masonry.held.get() == Some(held) { set2(w, &f2, ev.position.x, b3.get()); cx.notify(); });
                    });
                }).absolute().inset_0())
                .on_mouse_down(MouseButton::Left, cx.listener(move |w, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    // a double click puts it back to the default
                    if ev.click_count == 2 { w.folder_page.masonry.set_look(&f1, true, |l| match held { Held::Size => l.size = None, Held::Gap => l.gap = None }); cx.notify(); return }
                    w.folder_page.masonry.held.set(Some(held)); set(w, &f1, ev.position.x, b2.get()); cx.notify();
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(|w, _, _, cx| w.release_masonry_slider(cx)))
                .on_mouse_up_out(MouseButton::Left, cx.listener(|w, _, _, cx| w.release_masonry_slider(cx)))
        };
        // the value in points beside its slider
        let value = |v: f32| div().w(px(26.)).flex_none().text_right().text_size(px(g.text)).text_color(color::muted_foreground()).child(format!("{}", v.round() as i32));
        let (f, f2) = (folder.to_string(), folder.to_string());
        let custom = look.size.is_some() || look.gap.is_some() || look.deep;
        vec![
            row(tr("大小", "Size")).child(slider(Held::Size, "masonry-size", look.size(), cx)).child(value(look.column())).into_any_element(),
            row(tr("间距", "Spacing")).child(slider(Held::Gap, "masonry-gap", look.gap(), cx)).child(value(look.spacing())).into_any_element(),
            design::MenuItem::new("masonry-deep").label(tr("显示子文件夹里的图片", "Pictures in subfolders")).switch(look.deep)
                .on_click(cx.listener(move |w, _, _, cx| { w.folder_page.masonry.set_look(&f, true, |l| l.deep = !l.deep); cx.notify(); })).into_any_element(),
            design::MenuItem::new("masonry-reset").label(tr("恢复默认", "Reset to default")).disabled(!custom)
                .on_click(cx.listener(move |w, _, _, cx| { w.folder_page.masonry.set_look(&f2, true, |l| { l.size = None; l.gap = None; l.deep = false; }); cx.notify(); })).into_any_element(),
        ]
    }

    fn release_masonry_slider(&mut self, cx: &mut Context<Self>) {
        if self.folder_page.masonry.held.take().is_none() { return }
        // written once the slider is let go
        if let Some(f) = self.folder_current.clone() { self.folder_page.masonry.set_look(&f, true, |_| {}); }
        cx.notify();
    }
}

/// A folder of its own (one with a 正文 is a page with child pages, a card like the others).
fn is_subfolder(e: &Entry) -> bool { e.meta.folder.is_some() && e.note.is_none() }
