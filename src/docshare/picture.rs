//! Shared raster and PNG path for desktop note images.

use anyhow::{Result, ensure};
use super::{Picture, SharePanel, share_hint, share_secondary, share_segment, share_tabs};
use crate::app::Workspace;
use crate::design::{Button, ButtonSize, Spinner, Swatch, Switch, color};
use crate::editor::view::Editor;
use crate::model::{Block, BlockKind, Document, RichText, Table, TableCell};
use crate::settings::tr;
use crate::ui::TipExt;
use futures::{FutureExt, channel::oneshot, future::{self, Shared}};
use gpui::{prelude::FluentBuilder, *};
use std::collections::HashMap;
use std::time::Duration;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};

pub(crate) const EXPORT_SCALE: f32 = if cfg!(mobile) { 5. } else { 3. };
const TILE_ROWS: u32 = 4096;
const PREVIEW_SCALE: f32 = 2.;
const PREVIEW_MAX_HEIGHT: f32 = 185.;
const CHARACTER_LIMIT: usize = 24_000;
const QINGYU_LINE_HEIGHT: f32 = 18.5;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct CardSize(f32);

impl CardSize {
    pub(crate) fn current() -> Self { Self::for_line_height(crate::editor_theme::body_line()) }
    fn for_line_height(line_height: f32) -> Self { Self(line_height / QINGYU_LINE_HEIGHT) }
    pub(crate) fn body_width(self) -> f32 { 352. * self.0 }
    pub(crate) fn width(self) -> Pixels { px(480. * self.0) }
    pub(crate) fn max_height(self) -> Pixels { px(600. * self.0) }
    fn max_body(self, mark: bool) -> Pixels { px(if mark { 440. } else { 472. } * self.0) }
    fn scene_height(self, body: Pixels, mark: bool) -> Pixels {
        let footer = if mark { 32. } else { 0. };
        (body + px((48. + footer + 80.) * self.0))
            .clamp(px(360. * self.0), self.max_height())
    }
}

#[derive(Clone, Default)]
struct PngOutput(Arc<Mutex<Vec<u8>>>);

impl Write for PngOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> { self.0.lock().unwrap().write(bytes) }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

fn png_stream(output: PngOutput, width: u32, height: u32) -> Result<png::StreamWriter<'static, PngOutput>> {
    let mut png = png::Encoder::new(output, width, height);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.set_compression(png::Compression::Fast);
    Ok(png.write_header()?.into_stream_writer_with_size(64 * 1024)?)
}

enum TileEncoding {
    Ready(Vec<u8>),
    /// A tile's pictures were still loading.
    Pending,
}

async fn encode_tiles(
    cx: &mut AsyncWindowContext,
    dimensions: Size<Pixels>,
    scale: f32,
    mut render: impl AsyncFnMut(&mut AsyncWindowContext, Size<Pixels>, Bounds<Pixels>) -> Result<OffscreenImage>,
) -> Result<TileEncoding> {
    let physical = dimensions.to_device_pixels(scale);
    ensure!(physical.width.0 > 0 && physical.height.0 > 0, "empty picture");
    let (width, rows) = (physical.width.0 as u32, physical.height.0 as u32);
    let viewport = size(px(width as f32 / scale), px(rows as f32 / scale));
    let output = PngOutput::default();
    let sink = output.clone();
    let mut encoder = cx.background_spawn(async move { png_stream(sink, width, rows) }).await?;
    for y in (0..rows).step_by(TILE_ROWS as usize) {
        let count = (rows - y).min(TILE_ROWS);
        let tile = Bounds::new(Point::new(px(0.), px(y as f32 / scale)),
            size(viewport.width, px(count as f32 / scale)));
        let rgba = match render(cx, viewport, tile).await? {
            OffscreenImage::Ready(rgba) => rgba,
            OffscreenImage::Pending(_) => return Ok(TileEncoding::Pending),
        };
        ensure!(rgba.dimensions() == (width, count), "incorrect GPUI offscreen size");
        encoder = cx.background_spawn(async move {
            encoder.write_all(rgba.as_raw())?;
            Ok::<_, io::Error>(encoder)
        }).await?;
    }
    cx.background_spawn(async move {
        encoder.finish()?;
        let bytes = std::mem::take(&mut *output.0.lock().unwrap());
        Ok(TileEncoding::Ready(bytes))
    }).await
}

pub(crate) async fn probe(height: f32, cx: &mut AsyncWindowContext) -> Result<Vec<u8>> {
    use gpui::{IntoElement, ParentElement, Styled, div, rgb};
    const SCALE: f32 = 2.;
    let session = cx.update(|_, cx| OffscreenSession::new(cx))?;
    let encoded = encode_tiles(cx, size(px(720.), px(height)), SCALE, async |cx, viewport, tile| {
        cx.update(|window, cx| {
            let before = (window.viewport_size(), window.scale_factor(), window.focused(cx));
            let build = |_: &mut gpui::Window, _: &mut gpui::App| {
                div().w(viewport.width).h(viewport.height).flex().flex_col().bg(rgb(0xf5eedf))
                    .children((0..(height as u32).div_ceil(137)).map(|i| {
                        div().flex_none().h(px(137.)).p(px(24.))
                            .bg(rgb(if i % 2 == 0 { 0xd1e7ee } else { 0xe8c29a }))
                            .child(format!("GPUI • 第 {} 行", i + 1))
                    })).into_any_element()
            };
            let image = window.render_element_offscreen(&session, viewport, tile, SCALE, cx, build)?;
            ensure!(before == (window.viewport_size(), window.scale_factor(), window.focused(cx)), "live window changed during export");
            Ok(image)
        })?
    }).await?;
    match encoded {
        TileEncoding::Ready(png) => Ok(png),
        TileEncoding::Pending => anyhow::bail!("unexpected dependency in picture probe"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum PictureBackground { Hills, Sea, Dusk, Orchard, Paper, Ink }

impl PictureBackground {
    const ALL: [Self; 6] = [Self::Hills, Self::Sea, Self::Dusk, Self::Orchard, Self::Paper, Self::Ink];

    pub(super) fn current() -> Self {
        let stored = crate::settings::prefs().share_picture_background;
        Self::ALL.into_iter().find(|background| background.key() == stored)
            .unwrap_or_else(|| if crate::theme::dark() { Self::Dusk } else { Self::Hills })
    }

    fn key(self) -> &'static str {
        match self { Self::Hills => "hills", Self::Sea => "sea", Self::Dusk => "dusk", Self::Orchard => "orchard", Self::Paper => "paper", Self::Ink => "ink" }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Hills => tr("山丘", "Hills"), Self::Sea => tr("海边", "Seaside"), Self::Dusk => tr("暮色", "Dusk"),
            Self::Orchard => tr("果园", "Orchard"), Self::Paper => tr("纸白", "Paper"), Self::Ink => tr("墨色", "Ink"),
        }
    }

    fn asset(self) -> Option<&'static str> {
        match self {
            Self::Hills => Some("note-picture/hills.webp"), Self::Sea => Some("note-picture/sea.webp"),
            Self::Dusk => Some("note-picture/dusk.webp"), Self::Orchard => Some("note-picture/orchard.webp"),
            Self::Paper | Self::Ink => None,
        }
    }

    fn thumbnail(self) -> Option<&'static str> {
        match self {
            Self::Hills => Some("note-picture/hills-thumb.webp"), Self::Sea => Some("note-picture/sea-thumb.webp"),
            Self::Dusk => Some("note-picture/dusk-thumb.webp"), Self::Orchard => Some("note-picture/orchard-thumb.webp"),
            Self::Paper | Self::Ink => None,
        }
    }

    // Solid presets from MiaoYanEditor's `note-picture.ts`.
    fn fill(self) -> u32 { if self == Self::Ink { 0x20140c } else { 0xf5eedf } }
}

/// The raster scale that fits a card of `card` points into a `box_w` × `box_h` pixel preview.
fn preview_scale(card: Size<Pixels>, box_w: f32, box_h: f32) -> f32 {
    (box_w / f32::from(card.width)).min(box_h / f32::from(card.height))
}

/// The preview as GPUI draws images (BGRA), from a pass rendered at the panel's size.
fn preview_image(mut rgba: image::RgbaImage) -> Arc<RenderImage> {
    for pixel in rgba.as_chunks_mut::<4>().0 { pixel.swap(0, 2); }
    Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]))
}

struct Prefix { left: usize, omitted: bool }

impl Prefix {
    fn text(&mut self, text: &RichText) -> RichText {
        if let Some((end, _)) = text.text.char_indices().nth(self.left) {
            self.left = 0;
            self.omitted = true;
            text.slice(0..end)
        } else {
            self.left -= text.text.chars().count();
            text.clone()
        }
    }

    fn blocks(&mut self, blocks: &[Block]) -> Vec<Block> {
        let mut prefix = Vec::new();
        for b in blocks {
            if self.left == 0 { self.omitted = true; break; }
            let text = self.text(&b.text);
            // A block separator or an atomic block also occupies space in the passage.
            self.left = self.left.saturating_sub(1);
            let kind = match &b.kind {
                BlockKind::Table(table) => BlockKind::Table(self.table(table)),
                kind => kind.clone(),
            };
            prefix.push(Block {
                id: b.id, kind, text, align: b.align, bg: b.bg.clone(),
                children: self.blocks(&b.children), folded: false, comments: Vec::new(),
            });
        }
        prefix
    }

    fn table(&mut self, table: &Table) -> Table {
        let mut rows = Vec::new();
        for row in &table.rows {
            if self.left == 0 { self.omitted = true; break; }
            self.left -= 1;
            rows.push(row.iter().map(|cell| TableCell {
                blocks: self.blocks(&cell.blocks), bg: cell.bg.clone(), valign: cell.valign.clone(),
                colspan: cell.colspan, rowspan: cell.rowspan,
            }).collect());
        }
        let mut table = Table {
            rows, col_widths: table.col_widths.clone(), nowrap: table.nowrap.clone(),
            header_rows: table.header_rows, header_col: table.header_col, caption: table.caption.clone(),
        };
        table.repair();
        table
    }
}

struct PictureSource { doc: Document, title: bool, selected: bool, truncated: bool }

fn picture_doc(core: &crate::editor::core::Core) -> PictureSource {
    use crate::editor::core::TITLE;
    let first = core.doc.blocks.first().map(|b| b.id);
    let selection = if let Some((table, range)) = core.cell_range() {
        Some((Some(table) == first && range.top == 0 && range.left == 0, core.selected_cells_content()))
    } else if core.in_block_mode() {
        Some((core.block_sel_ids().first().copied() == first, core.selected_whole_blocks_content()))
    } else if !core.sel.is_collapsed() {
        let start = core.ordered().0.block;
        Some((start == TITLE || Some(start) == first, core.selected_whole_blocks_content()))
    } else { None };
    let selected = selection.is_some();
    let (title, blocks) = match &selection {
        Some((title, blocks)) => (*title, blocks.as_slice()),
        None => (true, core.doc.blocks.as_slice()),
    };
    let mut prefix = Prefix { left: CHARACTER_LIMIT, omitted: false };
    let doc = Document {
        title: if title { prefix.text(&core.doc.title) } else { RichText::default() },
        icon: if title { core.doc.icon.clone() } else { None },
        blocks: prefix.blocks(blocks),
        ..Default::default()
    };
    PictureSource { doc, title, selected, truncated: prefix.omitted }
}

#[derive(Clone, Copy)]
struct CardLayout { scene_height: Pixels, body_height: Pixels, fades: bool }

impl CardLayout {
    fn new(dimensions: CardSize, content: Pixels, mark: bool, truncated: bool) -> Self {
        let body_height = content.min(dimensions.max_body(mark));
        Self { scene_height: dimensions.scene_height(body_height, mark), body_height, fades: truncated || content > body_height }
    }
}

type Wallpaper = Shared<Task<Option<Arc<RenderImage>>>>;

struct PicturePage {
    editor: Entity<Editor>,
    background: PictureBackground,
    wallpaper: Option<Arc<RenderImage>>,
    /// Every background's picture, decoded off the main thread as the tab opens.
    wallpapers: HashMap<PictureBackground, Wallpaper>,
    dimensions: CardSize,
    title: bool,
    mark: bool,
    layout: Option<CardLayout>,
}

impl Render for PicturePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dimensions = self.dimensions;
        let content = self.editor.update(cx, |editor, cx| editor.picture_content(dimensions.body_width(), self.title, window, cx));
        let Some(layout) = self.layout else { return content.into_any_element(); };
        let k = dimensions.0;
        let paper = crate::editor_theme::Theme::bg_body();
        let body = div().relative().w_full().h(layout.body_height).flex_none().overflow_hidden()
            .child(content)
            .when(layout.fades, |d| d.child(div().absolute().left_0().right_0().bottom_0()
                .h(px(62. * k).min(layout.body_height))
                .bg(linear_gradient(180., linear_color_stop(paper.opacity(0.), 0.), linear_color_stop(paper, 1.)))));
        let mark = div().h(px(32. * k)).flex_none().flex().items_baseline().gap(px(5. * k)).pt(px(14. * k))
            .font_family(crate::editor_theme::DOC_UI_FONT)
            .child(div().text_size(px(12. * k)).text_color(crate::editor_theme::Theme::primary()).child("✦"))
            .child(div().text_size(px(10. * k)).font_weight(FontWeight::SEMIBOLD)
                .text_color(color::muted_foreground()).child(tr("轻羽", "QingYu")));
        let mut shadow = crate::design::shadow::dialog();
        for layer in &mut shadow {
            layer.offset = point(layer.offset.x * k, layer.offset.y * k);
            layer.blur_radius *= k;
            layer.spread_radius *= k;
        }
        div().relative().w(dimensions.width()).h(layout.scene_height)
            .flex().flex_col().justify_center().items_center().bg(rgb(self.background.fill()))
            .children(self.wallpaper.clone().map(|wallpaper| img(wallpaper).absolute().inset_0().size_full().object_fit(ObjectFit::Cover)))
            .child(div().flex_none().w(px(400. * k)).p(px(24. * k)).rounded(px(20. * k))
                .bg(paper).shadow(shadow).child(body).when(self.mark, |d| d.child(mark)))
            .into_any_element()
    }
}

async fn wait_for_resources(cx: &AsyncWindowContext, deadline: web_time::Instant, waits: Vec<oneshot::Receiver<()>>) -> Result<()> {
    let time = deadline.saturating_duration_since(web_time::Instant::now());
    let waits = future::join_all(waits);
    futures::pin_mut!(waits);
    let timeout = cx.background_executor().timer(time);
    futures::pin_mut!(timeout);
    ensure!(matches!(future::select(waits, timeout).await, future::Either::Left(_)), "timed out loading note images");
    Ok(())
}

fn picture_look<T>(dark: bool, scale: f32, f: impl FnOnce() -> T) -> T {
    crate::theme::with_dark(dark, || crate::editor::image::with_picture_scale(scale, f))
}

/// What the panel's choices change: none of them changes the note's layout.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct CardLook { pub(super) background: PictureBackground, pub(super) dark: bool, pub(super) mark: bool }

/// The note laid out once for the panel. Background, look and mark only draw it again.
#[derive(Clone)]
pub(crate) struct PictureJob {
    page: Entity<PicturePage>,
    session: OffscreenSession,
    content: Pixels,
    truncated: bool,
    pub(super) selected: bool,
    pub(super) dimensions: CardSize,
}

impl PictureJob {
    fn layout(&self, mark: bool) -> CardLayout { CardLayout::new(self.dimensions, self.content, mark, self.truncated) }
}

fn decode_wallpaper(path: &'static str, cx: &App) -> Wallpaper {
    let renderer = cx.svg_renderer();
    cx.background_executor().spawn(async move {
        let bytes = crate::assets::get(path)?;
        Image::from_bytes(ImageFormat::Webp, bytes.to_vec()).to_image_data(renderer)
            .map_err(|error| log::warn!("share background {path}: {error:#}")).ok()
    }).shared()
}

async fn prepare_job(source: PictureSource, markdown: bool, dark: bool, cx: &mut AsyncWindowContext) -> Result<PictureJob> {
    let dimensions = CardSize::current();
    let PictureSource { doc, title, selected, truncated } = source;
    let page = cx.update(|window, cx| {
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(doc, 0, Default::default(), window, cx);
            editor.read_only = true;
            editor.markdown = markdown;
            editor
        });
        let wallpapers = PictureBackground::ALL.into_iter()
            .filter_map(|background| Some((background, decode_wallpaper(background.asset()?, cx))))
            .collect();
        cx.new(|cx: &mut Context<PicturePage>| {
            cx.on_release(|page, cx| {
                let decoded: Vec<_> = page.wallpapers.values().filter_map(|w| w.peek().cloned().flatten()).collect();
                for image in decoded { cx.defer(move |cx| cx.drop_image(image, None)); }
            }).detach();
            PicturePage { editor, background: PictureBackground::Paper, wallpaper: None, wallpapers, dimensions, title, mark: true, layout: None }
        })
    })?;
    let session = cx.update(|_, cx| OffscreenSession::new(cx))?;
    let deadline = web_time::Instant::now() + Duration::from_secs(65);
    let viewport = size(dimensions.width(), dimensions.max_height());
    let content = loop {
        let (size, waits) = cx.update(|window, cx| picture_look(dark, EXPORT_SCALE, || {
            let _span = crate::devtools::span("share-picture-layout");
            window.measure_offscreen_element(&session, viewport, EXPORT_SCALE, cx, |_, _| page.clone().into_any_element())
        }))?;
        if waits.is_empty() { break size.height; }
        wait_for_resources(cx, deadline, waits).await?;
    };
    Ok(PictureJob { page, session, content, truncated, selected, dimensions })
}

/// One region of the card at `scale`, retried until the pictures in it have arrived.
async fn render_region(job: &PictureJob, look: CardLook, tile: Bounds<Pixels>, scale: f32, cx: &mut AsyncWindowContext) -> Result<image::RgbaImage> {
    let decoding = cx.update(|_, cx| job.page.read(cx).wallpapers.get(&look.background).cloned())?;
    let wallpaper = match decoding { Some(decoding) => decoding.await, None => None };
    let layout = job.layout(look.mark);
    let viewport = size(job.dimensions.width(), job.dimensions.max_height());
    let deadline = web_time::Instant::now() + Duration::from_secs(65);
    loop {
        // Set together with the pass: a preview and an export may be drawing the same page.
        let pass = cx.update(|window, cx| {
            job.page.update(cx, |page, _| {
                page.background = look.background;
                page.mark = look.mark;
                page.wallpaper = wallpaper.clone();
                page.layout = Some(layout);
            });
            picture_look(look.dark, scale, || {
                let _span = crate::devtools::span("share-picture-tile");
                window.render_element_offscreen(&job.session, viewport, tile, scale, cx, |_, _| job.page.clone().into_any_element())
            })
        })??;
        match pass {
            OffscreenImage::Ready(pixels) => return Ok(pixels),
            OffscreenImage::Pending(waits) => wait_for_resources(cx, deadline, waits).await?,
        }
    }
}

/// The panel's preview, drawn by GPUI at the preview's own size: nothing is
/// encoded, decoded or resized on the way.
async fn render_preview(job: &PictureJob, look: CardLook, cx: &mut AsyncWindowContext) -> Result<(Arc<RenderImage>, bool)> {
    let layout = job.layout(look.mark);
    let card = size(job.dimensions.width(), layout.scene_height);
    // The widest panel, so widening an already-open popover keeps a 2× preview.
    let box_w = ((super::MAX_PANEL_WIDTH - 2. * super::PANEL_INSET) * PREVIEW_SCALE).ceil();
    let scale = preview_scale(card, box_w, PREVIEW_MAX_HEIGHT * PREVIEW_SCALE);
    let rgba = render_region(job, look, Bounds::new(Point::default(), card), scale, cx).await?;
    Ok((cx.background_spawn(async move { preview_image(rgba) }).await, layout.fades))
}

/// The full-size PNG, made only when it is copied, saved or shared.
async fn render_png(job: &PictureJob, look: CardLook, scale: f32, cx: &mut AsyncWindowContext) -> Result<Arc<Image>> {
    let layout = job.layout(look.mark);
    // render_region waits for a region's pictures itself, so no tile comes back pending.
    let encoded = encode_tiles(cx, size(job.dimensions.width(), layout.scene_height), scale, async |cx, _, tile| {
        render_region(job, look, tile, scale, cx).await.map(OffscreenImage::Ready)
    }).await?;
    match encoded {
        TileEncoding::Ready(png) => Ok(Arc::new(Image::from_bytes(ImageFormat::Png, png))),
        TileEncoding::Pending => anyhow::bail!("a note picture tile came back pending"),
    }
}

pub(crate) async fn render_open_note(
    editor: Entity<Editor>, dark: bool, mark: bool, scale: f32, cx: &mut AsyncWindowContext,
) -> Result<(Arc<Image>, Arc<RenderImage>, bool)> {
    let (source, markdown) = cx.update(|_, cx| {
        let editor = editor.read(cx);
        (picture_doc(&editor.core), editor.markdown)
    })?;
    let job = prepare_job(source, markdown, dark, cx).await?;
    let look = CardLook { background: PictureBackground::Paper, dark, mark };
    let (preview, fades) = render_preview(&job, look, cx).await?;
    Ok((render_png(&job, look, scale, cx).await?, preview, fades))
}

fn look_of(p: &SharePanel) -> CardLook {
    CardLook { background: p.picture_background, dark: p.picture_dark, mark: p.picture_mark }
}

impl Workspace {
    /// Draws the preview for the panel's choices. The note is laid out the first time only (and
    /// again if the theme changed the card's size); the preview on screen stays until the new one
    /// is ready.
    pub(super) fn prepare_share_picture(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.share_panel else { return };
        let look = look_of(p);
        let job = p.picture_job.clone().filter(|job| job.dimensions == CardSize::current());
        let source = match (&job, &self.editor) {
            (Some(_), _) => None,
            (None, Some(editor)) => { let editor = editor.read(cx); Some((picture_doc(&editor.core), editor.markdown)) }
            (None, None) => return,
        };
        if !matches!(p.picture, Picture::Ready { .. }) { p.picture = Picture::Rendering; }
        let focus = p.focus.clone();
        p.picture_render = Some(cx.spawn_in(window, async move |this, cx| {
            let result = async {
                let job = match (job, source) {
                    (Some(job), _) => job,
                    (None, Some((source, markdown))) => {
                        let job = prepare_job(source, markdown, look.dark, cx).await?;
                        this.update(cx, |w, _| if let Some(p) = &mut w.share_panel && p.focus == focus {
                            p.picture_job = Some(job.clone());
                            p.picture_png = None;
                        })?;
                        job
                    }
                    (None, None) => unreachable!("a source is read whenever there is no job"),
                };
                let (preview, fades) = render_preview(&job, look, cx).await?;
                Ok::<_, anyhow::Error>((preview, fades, job.selected))
            }.await;
            let _ = this.update(cx, |w, cx| {
                if let Some(p) = &mut w.share_panel && p.focus == focus {
                    p.picture = match result {
                        Ok((preview, fades, selected)) => {
                            let preview = cx.new(|cx: &mut Context<Arc<RenderImage>>| {
                                cx.on_release(|frame, cx| {
                                    let frame = frame.clone();
                                    cx.defer(move |cx| cx.drop_image(frame, None));
                                }).detach();
                                preview
                            });
                            Picture::Ready { preview, fades, selected }
                        }
                        Err(error) => {
                            log::warn!("note image: {error:#}");
                            Picture::Failed(tr("无法生成图片，请重试。", "Could not generate the image. Try again."))
                        }
                    };
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    /// Runs `then` with the full-size PNG for the panel's choices, made now unless it already was.
    fn with_picture_png(&mut self, window: &Window, cx: &mut Context<Self>,
        then: impl FnOnce(&mut Workspace, Arc<Image>, &mut Window, &mut Context<Workspace>) + 'static) {
        let Some(p) = &mut self.share_panel else { return };
        let look = look_of(p);
        if let Some((made, png)) = &p.picture_png && *made == look {
            let png = png.clone();
            cx.spawn_in(window, async move |this, cx| { let _ = this.update_in(cx, |w, window, cx| then(w, png, window, cx)); }).detach();
            return;
        }
        let Some(job) = p.picture_job.clone() else { return };
        if p.picture_exporting { return; }
        p.picture_exporting = true;
        let focus = p.focus.clone();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let png = render_png(&job, look, EXPORT_SCALE, cx).await;
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(p) = &mut w.share_panel && p.focus == focus {
                    p.picture_exporting = false;
                    if let Ok(png) = &png { p.picture_png = Some((look, png.clone())); }
                }
                match png {
                    Ok(png) => then(w, png, window, cx),
                    Err(error) => {
                        log::warn!("note image: {error:#}");
                        w.show_toast_kind(crate::ui::ToastKind::Error, tr("无法生成图片，请重试。", "Could not generate the image. Try again."), cx);
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn share_picture(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let p = self.share_panel.as_ref().unwrap();
        let backgrounds = div().flex_none().flex().items_center().gap(px(5.))
            .child(share_hint(tr("背景", "Background")).flex_1())
            .children(PictureBackground::ALL.into_iter().enumerate().map(|(i, background)| {
                let selected = p.picture_background == background;
                let thumbnail = Swatch::new(("share-bg-preview", i), rgb(background.fill()).into()).selected(selected).rounded_full()
                    .when_some(background.thumbnail(), |d, source| d.child(img(source).size_full().object_fit(ObjectFit::Cover).rounded_full()));
                Button::ghost(("share-bg", i)).sized(ButtonSize::Xs).rounded_full().tip(background.label(), None).child(thumbnail)
                    .on_click(cx.listener(move |w, _, window, cx| {
                        let Some(p) = &mut w.share_panel else { return };
                        if p.picture_background == background { return; }
                        p.picture_background = background;
                        w.set_pref(|p| p.share_picture_background = background.key().into(), cx);
                        w.prepare_share_picture(window, cx);
                        cx.notify();
                    }))
            }));
        let theme = share_tabs().w(px(108.)).children([false, true].map(|dark| {
            share_segment(if dark { "share-picture-dark" } else { "share-picture-light" },
                if dark { tr("深色", "Dark") } else { tr("浅色", "Light") }).selected(p.picture_dark == dark)
                .on_click(cx.listener(move |w, _, window, cx| {
                    let Some(p) = &mut w.share_panel else { return };
                    if p.picture_dark == dark { return; }
                    p.picture_dark = dark;
                    w.set_pref(|p| p.share_picture_dark = Some(dark), cx);
                    w.prepare_share_picture(window, cx);
                }))
        }));
        let mark = Button::ghost("share-picture-mark").px(px(2.)).gap(px(6.)).flex_row_reverse()
            .label(tr("轻羽标记", "QingYu mark")).child(Switch::new(p.picture_mark).keyed("picture-brand-switch"))
            .on_click(cx.listener(|w, _, window, cx| {
                let Some(p) = &mut w.share_panel else { return };
                let mark = !p.picture_mark;
                p.picture_mark = mark;
                w.set_pref(|p| p.share_picture_mark = mark, cx);
                w.prepare_share_picture(window, cx);
            }));
        let options = div().flex_none().flex().items_center().justify_between().child(theme).child(mark);
        let panel = div().min_h(px(0.)).flex().flex_col().gap(px(10.))
            .child(share_hint(tr("将笔记转成图片，方便发送或发布。", "Turn the note into an image to send or publish.")).flex_none());
        let (preview, fades, selected) = match &p.picture {
            Picture::Ready { preview, fades, selected, .. } => (preview.read(cx).clone(), *fades, *selected),
            Picture::Idle | Picture::Rendering => return panel.child(div().flex().items_center().gap(px(8.)).child(Spinner::new(14.)).child(share_hint(tr("正在生成图片…", "Generating image…"))))
                .child(backgrounds).child(options),
            Picture::Failed(error) => return panel.child(share_hint(*error))
                .child(backgrounds).child(options)
                .child(Button::outline("share-retry-image").label(tr("重试", "Retry"))
                    .on_click(cx.listener(|w, _, window, cx| { w.prepare_share_picture(window, cx); cx.notify(); }))),
        };
        let size = preview.size(0);
        let ratio = size.width.0 as f32 / size.height.0 as f32;
        let height = (width / ratio).min(PREVIEW_MAX_HEIGHT);
        let busy = p.picture_exporting;
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let share = Some(share_secondary("share-send-image").label(tr("分享…", "Share…")).disabled(busy)
            .on_click(cx.listener(|w, _, window, cx| {
                w.with_picture_png(window, cx, |w, image, window, cx| {
                    let Some(_title) = w.share_panel.as_ref().map(|p| p.title.clone()) else { return };
                    w.close_doc_share(cx);
                    #[cfg(target_os = "macos")]
                    if let Some(bounds) = w.folder_page.anchor("doc-share") { super::mac::share_image(window, bounds, &image); }
                    #[cfg(target_os = "windows")]
                    w.share_windows_image(window, _title, image, cx);
                });
            })));
        #[cfg(target_os = "linux")]
        let share: Option<Button> = None;
        panel
            .child(div().id("share-image-preview").relative().w_full().h(px(height)).min_h(px(0.))
                .child(img(preview).absolute().inset_0().size_full().object_fit(ObjectFit::Contain).rounded(px(crate::design::R - 4.))))
            .when(fades, |d| d.child(share_hint(if selected {
                tr("选区过长，图片末尾会淡出。可缩小选区以显示全部。", "The selection is too long, so the image fades out. Select less to show it all.")
            } else {
                tr("笔记过长，图片末尾会淡出。可选择一段内容再分享。", "The note is too long, so the image fades out. Select a passage to share.")
            }).flex_none()))
            .child(backgrounds).child(options)
            .child(div().flex_none().flex().gap(px(6.))
                .child(Button::primary("share-copy-image").sized(ButtonSize::Tool).flex_1().label(tr("复制图片", "Copy image")).disabled(busy)
                    .on_click(cx.listener(|w, _, window, cx| {
                        w.with_picture_png(window, cx, |w, image, _, cx| {
                            let mut fake = crate::clipboard::FAKE_CLIPBOARD.lock().unwrap();
                            if let Some(f) = fake.as_mut() { *f = crate::clipboard::FakeClipboard { images: vec![(*image).clone()], ..Default::default() }; }
                            else { cx.write_to_clipboard(ClipboardItem::new_image(&image)); }
                            drop(fake);
                            w.close_doc_share(cx);
                            w.show_toast(tr("图片已复制", "Image copied"), cx);
                        });
                    })))
                .child(share_secondary("share-save-image").label(tr("保存…", "Save…")).disabled(busy)
                    .on_click(cx.listener(|w, _, window, cx| {
                        w.with_picture_png(window, cx, |w, image, window, cx| {
                            let Some(SharePanel { title, focus, .. }) = &w.share_panel else { return };
                            let focus = focus.clone();
                            let name = title.replace(['/', ':', '\\'], "_");
                            let path = crate::transfer::save_path(&format!("{name}.png"), cx);
                            cx.spawn_in(window, async move |this, cx| {
                                let Some(path) = path.await else { return };
                                let saved = cx.background_spawn(async move { std::fs::write(path, &image.bytes).is_ok() }).await;
                                let _ = this.update(cx, |w, cx| {
                                    if saved {
                                        if w.share_panel.as_ref().is_some_and(|p| p.focus == focus) { w.close_doc_share(cx); }
                                        w.show_toast(tr("图片已保存", "Image saved"), cx);
                                    }
                                    else { w.show_toast_kind(crate::ui::ToastKind::Error, tr("无法保存图片", "Could not save image"), cx); }
                                });
                            }).detach();
                        });
                    })))
                .children(share))
    }
}

#[cfg(test)]
mod tests {
    use super::{CardLayout, CardSize, CHARACTER_LIMIT, picture_doc, preview_image, preview_scale};
    use crate::editor::core::{Core, Pos, Selection, TITLE};
    use crate::model::{Block, Cover, Document, RichText};

    #[test]
    fn picture_selection_does_not_include_unselected_blocks() {
        let mut first = Block::text("selected paragraph");
        first.children.push(Block::text("unselected child"));
        let last = Block::text("unselected trailing paragraph");
        let (a, b) = (first.id, last.id);
        let mut core = Core::new(Document { title: RichText::plain("note title"), blocks: vec![first, last], ..Default::default() });
        core.sel = Selection { anchor: Pos::new(a, 2), head: Pos::new(a, 6) };
        let picture = picture_doc(&core);
        assert!(picture.title);
        let doc = picture.doc;
        assert_eq!(doc.blocks.len(), 1);
        assert_eq!(doc.blocks[0].text.text, "selected paragraph");
        assert!(doc.blocks[0].children.is_empty());
        core.sel = Selection { anchor: Pos::new(TITLE, 1), head: Pos::new(TITLE, 4) };
        let picture = picture_doc(&core);
        assert!(picture.title && picture.doc.blocks.is_empty());
        core.sel = Selection { anchor: Pos::new(a, 2), head: Pos::new(b, 0) };
        assert_eq!(picture_doc(&core).doc.blocks.len(), 1);
        core.sel = Selection { anchor: Pos::new(b, 2), head: Pos::new(b, 6) };
        let picture = picture_doc(&core);
        assert!(!picture.title && picture.doc.title.is_empty());
        core.sel = Selection::caret(Pos::new(b, 2));
        assert!(picture_doc(&core).title);
    }

    #[test]
    fn picture_uses_the_note_title_without_the_editor_cover() {
        let core = Core::new(Document {
            title: RichText::plain("Covered note"),
            cover: Some(Cover { src: "cover.png".to_owned(), x: 0., y: 0. }),
            ..Default::default()
        });
        let picture = picture_doc(&core);
        assert!(picture.title && picture.doc.cover.is_none());
        assert_eq!(picture.doc.title.text, "Covered note");
    }

    #[test]
    fn picture_preview_fits_the_card_into_the_panel_box() {
        use gpui::{px, size};
        // A tall card fills the box's height, a wide one its width; the aspect stays.
        let tall = size(px(571.), px(714.));
        let scale = preview_scale(tall, 608., 370.);
        assert_eq!(tall.to_device_pixels(scale), size(gpui::DevicePixels(296), gpui::DevicePixels(370)));
        let wide = size(px(571.), px(300.));
        assert_eq!(wide.to_device_pixels(preview_scale(wide, 608., 370.)).width, gpui::DevicePixels(608));
        let preview = preview_image(image::RgbaImage::from_pixel(3, 2, image::Rgba([17, 41, 99, 255])));
        assert_eq!((preview.size(0).width.0, preview.size(0).height.0), (3, 2));
        assert_eq!(preview.as_bytes(0).unwrap()[..4], [99, 41, 17, 255]);
    }

    #[test]
    fn picture_mark_reserves_body_height_and_theme_scales_the_card() {
        let base = CardSize::for_line_height(18.5);
        let height = gpui::px(450.);
        let marked = CardLayout::new(base, height, true, false);
        let unmarked = CardLayout::new(base, height, false, false);
        assert_eq!(marked.body_height, gpui::px(440.));
        assert!(marked.fades && !unmarked.fades);
        assert_eq!(unmarked.body_height, height);
        assert_eq!(base.max_body(false), gpui::px(472.));
        assert_eq!(marked.scene_height, gpui::px(600.));
        let craft = CardSize::for_line_height(22.);
        let feishu = CardSize::for_line_height(26.);
        assert!((craft.body_width() - 418.595).abs() < 0.01);
        assert!(feishu.width() > craft.width());
    }

    #[test]
    fn picture_limit_takes_only_the_unicode_prefix() {
        let core = Core::new(Document {
            blocks: vec![Block::text(&"羽".repeat(CHARACTER_LIMIT + 1)), Block::text("later")],
            ..Default::default()
        });
        let picture = picture_doc(&core);
        assert!(picture.truncated);
        assert_eq!(picture.doc.blocks.len(), 1);
        assert_eq!(picture.doc.blocks[0].text.text.chars().count(), CHARACTER_LIMIT);
        assert!(CardLayout::new(CardSize::for_line_height(22.), gpui::px(80.), true, picture.truncated).fades);
    }
}
