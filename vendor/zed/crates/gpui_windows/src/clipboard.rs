use std::{borrow::Cow, sync::LazyLock};

use anyhow::Result;
use collections::FxHashMap;
use itertools::Itertools;
use windows::Win32::{
    Foundation::{HANDLE, HGLOBAL},
    System::{
        DataExchange::{
            CloseClipboard, CountClipboardFormats, EmptyClipboard, EnumClipboardFormats,
            GetClipboardData, GetClipboardFormatNameW, GetClipboardSequenceNumber,
            IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
        },
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
        Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT},
    },
    UI::Shell::{DragQueryFileW, HDROP},
};
use windows::core::{Owned, PCWSTR};

use gpui::{
    ClipboardEntry, ClipboardItem, ClipboardString, ExternalPaths, Image, ImageFormat, hash,
};

const DRAGDROP_GET_FILES_COUNT: u32 = 0xFFFFFFFF;

static CLIPBOARD_HASH_FORMAT: LazyLock<u32> =
    LazyLock::new(|| register_clipboard_format(windows::core::w!("GPUI internal text hash")));
static CLIPBOARD_METADATA_FORMAT: LazyLock<u32> =
    LazyLock::new(|| register_clipboard_format(windows::core::w!("GPUI internal metadata")));
/// quiet.md: CF_HTML, what Word and browsers read and write formatted text as.
static CLIPBOARD_HTML_FORMAT: LazyLock<u32> =
    LazyLock::new(|| register_clipboard_format(windows::core::w!("HTML Format")));
static CLIPBOARD_SVG_FORMAT: LazyLock<u32> =
    LazyLock::new(|| register_clipboard_format(windows::core::w!("image/svg+xml")));
static CLIPBOARD_GIF_FORMAT: LazyLock<u32> =
    LazyLock::new(|| register_clipboard_format(windows::core::w!("GIF")));
static CLIPBOARD_PNG_FORMAT: LazyLock<u32> =
    LazyLock::new(|| register_clipboard_format(windows::core::w!("PNG")));
static CLIPBOARD_JPG_FORMAT: LazyLock<u32> =
    LazyLock::new(|| register_clipboard_format(windows::core::w!("JFIF")));

static IMAGE_FORMATS_MAP: LazyLock<FxHashMap<u32, ImageFormat>> = LazyLock::new(|| {
    let mut map = FxHashMap::default();
    map.insert(*CLIPBOARD_PNG_FORMAT, ImageFormat::Png);
    map.insert(*CLIPBOARD_GIF_FORMAT, ImageFormat::Gif);
    map.insert(*CLIPBOARD_JPG_FORMAT, ImageFormat::Jpeg);
    map.insert(*CLIPBOARD_SVG_FORMAT, ImageFormat::Svg);
    map
});

fn register_clipboard_format(format: PCWSTR) -> u32 {
    let ret = unsafe { RegisterClipboardFormatW(format) };
    if ret == 0 {
        panic!(
            "Error when registering clipboard format: {}",
            std::io::Error::last_os_error()
        );
    }
    log::debug!(
        "Registered clipboard format {} as {}",
        unsafe { format.display() },
        ret
    );
    ret
}

fn get_clipboard_data(format: u32) -> Option<LockedGlobal> {
    let global = HGLOBAL(unsafe { GetClipboardData(format).ok() }?.0);
    LockedGlobal::lock(global)
}

pub(crate) fn write_to_clipboard(item: ClipboardItem) {
    let written = {
        let Some(_clip) = ClipboardGuard::open() else {
            return;
        };
        (|| -> Result<()> {
            unsafe { EmptyClipboard()? };
            for entry in item.entries() {
                match entry {
                    ClipboardEntry::String(string) => write_string(string)?,
                    ClipboardEntry::Image(image) => write_image(image)?,
                    ClipboardEntry::ExternalPaths(_) => {}
                }
            }
            Ok(())
        })()
    };

    match written {
        Ok(()) => {
            let bitmap = item.entries().iter().find_map(|entry| match entry {
                ClipboardEntry::Image(image) if image.format != ImageFormat::Svg => Some(image.clone()),
                _ => None,
            });
            if let Some(image) = bitmap {
                add_bitmap_later(image);
            }
        }
        Err(e) => log::error!("Failed to write to clipboard: {e}"),
    }
}

pub(crate) fn read_from_clipboard() -> Option<ClipboardItem> {
    let _clip = ClipboardGuard::open()?;

    let mut entries = Vec::new();
    let mut have_text = false;
    let mut have_image = false;
    let mut have_files = false;

    let count = unsafe { CountClipboardFormats() };
    let mut format = 0;
    for _ in 0..count {
        format = unsafe { EnumClipboardFormats(format) };

        if !have_text && format == CF_UNICODETEXT.0 as u32 {
            if let Some(entry) = read_string() {
                entries.push(entry);
                have_text = true;
            }
        } else if !have_image && is_image_format(format) {
            if let Some(entry) = read_image(format) {
                entries.push(entry);
                have_image = true;
            }
        } else if !have_files && format == CF_HDROP.0 as u32 {
            if let Some(entry) = read_files() {
                entries.push(entry);
                have_files = true;
            }
        }
    }

    quiet_md_adjust(&mut entries);
    if entries.is_empty() {
        log_unsupported_clipboard_formats();
        return None;
    }
    Some(ClipboardItem { entries })
}

/// quiet.md: what the document can paste. A bitmap tool may list CF_DIB
/// before its PNG: take the PNG, or turn the bitmap into one (a document
/// stores it, and BMP files are large). Copied files that are all images
/// paste as those images; other copied files paste as their paths, one per
/// line, when there is no text.
fn quiet_md_adjust(entries: &mut Vec<ClipboardEntry>) {
    let available = |f: u32| unsafe { IsClipboardFormatAvailable(f) }.is_ok();
    let image_ix = entries.iter().position(|e| matches!(e, ClipboardEntry::Image(_)));
    if let Some(ix) = image_ix
        && let ClipboardEntry::Image(image) = &entries[ix]
        && image.format == ImageFormat::Bmp
    {
        let png = [*CLIPBOARD_PNG_FORMAT, *CLIPBOARD_JPG_FORMAT, *CLIPBOARD_GIF_FORMAT, *CLIPBOARD_SVG_FORMAT]
            .into_iter()
            .filter(|f| available(*f))
            .find_map(read_image)
            .or_else(|| {
                let bytes = convert_to_png(&dib_to_bmp(get_clipboard_data(CF_DIB.0 as u32)?.as_bytes())?, ImageFormat::Bmp)?;
                let id = hash(&bytes);
                Some(ClipboardEntry::Image(Image { format: ImageFormat::Png, bytes, id }))
            });
        match png {
            Some(png) => entries[ix] = png,
            None => { entries.remove(ix); }
        }
    }
    let has_image = entries.iter().any(|e| matches!(e, ClipboardEntry::Image(_)));
    let has_text = entries.iter().any(|e| matches!(e, ClipboardEntry::String(_)));
    let files: Vec<std::path::PathBuf> = entries.iter().find_map(|e| match e {
        ClipboardEntry::ExternalPaths(paths) => Some(paths.paths().to_vec()),
        _ => None,
    }).unwrap_or_default();
    if !has_image && !files.is_empty() {
        let images: Vec<_> = files.iter().map_while(|f| read_image_file(f)).collect();
        if images.len() == files.len() {
            entries.extend(images);
        } else if !has_text {
            let text = files.iter().map(|f| f.to_string_lossy()).join("\n");
            entries.push(ClipboardEntry::String(ClipboardString::new(text)));
        }
    }
}

/// quiet.md: a copied image file, read as the image it holds.
fn read_image_file(path: &std::path::Path) -> Option<ClipboardEntry> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let format = match ext.as_str() {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "gif" => ImageFormat::Gif,
        "webp" => ImageFormat::Webp,
        "bmp" => ImageFormat::Bmp,
        "svg" => ImageFormat::Svg,
        _ => return None,
    };
    let bytes = std::fs::read(path).map_err(|e| log::warn!("Failed to read copied image {path:?}: {e}")).ok()?;
    let id = hash(&bytes);
    Some(ClipboardEntry::Image(Image { format, bytes, id }))
}

/// quiet.md: a device-independent bitmap as a BMP file. Only a 40-byte
/// BITMAPINFOHEADER keeps BI_BITFIELDS / BI_ALPHABITFIELDS masks after the
/// header; V4 and V5 headers hold them inside (upstream's
/// convert_dib_to_bmp adds 12 bytes for those too and shifts the picture).
fn dib_to_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    let u32_at = |i: usize| Some(u32::from_le_bytes(dib.get(i..i + 4)?.try_into().ok()?));
    let header = u32_at(0)?;
    if header < 40 || dib.len() < header as usize {
        return None;
    }
    let bits = u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?);
    let compression = u32_at(16)?;
    let used = u32_at(32)?;
    let masks = match (header, compression) {
        (40, 3) => 12,
        (40, 6) => 16,
        _ => 0,
    };
    let colors = if used > 0 { used } else if bits <= 8 { 1 << bits } else { 0 };
    let offset = 14 + header + masks + colors * 4;
    let mut bmp = Vec::with_capacity(14 + dib.len());
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&(14 + dib.len() as u32).to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&offset.to_le_bytes());
    bmp.extend_from_slice(dib);
    Some(bmp)
}

pub(crate) fn with_file_names<F>(hdrop: HDROP, mut f: F)
where
    F: FnMut(String),
{
    let file_count = unsafe { DragQueryFileW(hdrop, DRAGDROP_GET_FILES_COUNT, None) };
    for file_index in 0..file_count {
        let filename_length = unsafe { DragQueryFileW(hdrop, file_index, None) } as usize;
        let mut buffer = vec![0u16; filename_length + 1];
        let ret = unsafe { DragQueryFileW(hdrop, file_index, Some(buffer.as_mut_slice())) };
        if ret == 0 {
            log::error!("unable to read file name of dragged file");
            continue;
        }
        match String::from_utf16(&buffer[0..filename_length]) {
            Ok(file_name) => f(file_name),
            Err(e) => log::error!("dragged file name is not UTF-16: {}", e),
        }
    }
}

fn set_clipboard_bytes<T>(data: &[T], format: u32) -> Result<()> {
    unsafe {
        let global = Owned::new(GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of_val(data))?);
        let ptr = GlobalLock(*global);
        anyhow::ensure!(!ptr.is_null(), "GlobalLock returned null");
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr as _, data.len());
        GlobalUnlock(*global).ok();
        SetClipboardData(format, Some(HANDLE(global.0)))?;
        // SetClipboardData succeeded — the system now owns the memory.
        std::mem::forget(global);
    }
    Ok(())
}

fn get_clipboard_string(format: u32) -> Option<String> {
    let locked = get_clipboard_data(format)?;
    let bytes = locked.as_bytes();
    let words_len = bytes.len() / std::mem::size_of::<u16>();
    if words_len == 0 {
        return Some(String::new());
    }
    let slice = unsafe { std::slice::from_raw_parts(bytes.as_ptr() as *const u16, words_len) };
    let actual_len = slice.iter().position(|&c| c == 0).unwrap_or(words_len);
    Some(String::from_utf16_lossy(&slice[..actual_len]))
}

fn is_image_format(format: u32) -> bool {
    IMAGE_FORMATS_MAP.contains_key(&format) || format == CF_DIB.0 as u32
}

fn write_string(item: &ClipboardString) -> Result<()> {
    // CF_UNICODETEXT is null-terminated, so replace embedded NUL characters with spaces.
    let text = if item.text.contains('\0') {
        Cow::Owned(item.text.replace('\0', " "))
    } else {
        Cow::Borrowed(item.text.as_str())
    };
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect_vec();
    set_clipboard_bytes(&wide, CF_UNICODETEXT.0 as u32)?;

    if let Some(metadata) = item.metadata.as_ref() {
        let hash_bytes = ClipboardString::text_hash(&text).to_ne_bytes();
        set_clipboard_bytes(&hash_bytes, *CLIPBOARD_HASH_FORMAT)?;

        let wide: Vec<u16> = metadata.encode_utf16().chain(Some(0)).collect_vec();
        set_clipboard_bytes(&wide, *CLIPBOARD_METADATA_FORMAT)?;
    }
    // quiet.md: the HTML flavor, UTF-8 and NUL-terminated (its header's offsets count bytes).
    if let Some(html) = item.html.as_ref() {
        let bytes: Vec<u8> = html.bytes().filter(|&b| b != 0).chain(Some(0)).collect();
        set_clipboard_bytes(&bytes, *CLIPBOARD_HTML_FORMAT)?;
    }
    Ok(())
}

fn write_image(item: &Image) -> Result<()> {
    let native_format = match item.format {
        ImageFormat::Svg => Some(*CLIPBOARD_SVG_FORMAT),
        ImageFormat::Gif => Some(*CLIPBOARD_GIF_FORMAT),
        ImageFormat::Png => Some(*CLIPBOARD_PNG_FORMAT),
        ImageFormat::Jpeg => Some(*CLIPBOARD_JPG_FORMAT),
        _ => None,
    };
    if let Some(format) = native_format {
        set_clipboard_bytes(item.bytes(), format)?;
    }

    // Also provide a PNG copy for broad compatibility.
    // SVG can't be rasterized by the image crate, so skip it.
    if item.format != ImageFormat::Svg && native_format != Some(*CLIPBOARD_PNG_FORMAT) {
        if let Some(png_bytes) = convert_to_png(item.bytes(), item.format) {
            set_clipboard_bytes(&png_bytes, *CLIPBOARD_PNG_FORMAT)?;
        }
    }
    Ok(())
}

/// quiet.md: Paint and many chat apps paste only CF_DIB. Decoding a tall
/// picture and filling its bitmap takes long enough to stall the window, so
/// the copy returns with PNG and a worker adds the bitmap afterwards. If
/// anything else reaches the clipboard meanwhile, the bitmap is dropped.
fn add_bitmap_later(image: Image) {
    let sequence = unsafe { GetClipboardSequenceNumber() };
    let worker = std::thread::Builder::new().name("clipboard-bitmap".into()).spawn(move || {
        let Some(format) = gpui_to_image_format(image.format) else { return };
        let pixels = match image::load_from_memory_with_format(image.bytes(), format) {
            Ok(decoded) => decoded.into_rgba8(),
            Err(error) => {
                log::warn!("Failed to decode clipboard bitmap: {error}");
                return;
            }
        };
        let Some(len) = dib_len(pixels.width(), pixels.height()) else { return };
        // Filled before the clipboard is opened, so it is held only for the handover.
        let global = match unsafe { GlobalAlloc(GMEM_MOVEABLE, len) } {
            Ok(global) => unsafe { Owned::new(global) },
            Err(error) => {
                log::warn!("No memory for the clipboard bitmap ({len} bytes): {error}");
                return;
            }
        };
        unsafe {
            let ptr = GlobalLock(*global);
            if ptr.is_null() { return; }
            write_dib(&pixels, std::slice::from_raw_parts_mut(ptr as *mut u8, len));
            GlobalUnlock(*global).ok();
        }
        drop(pixels);
        if unsafe { GetClipboardSequenceNumber() } != sequence { return; }
        let Some(_clip) = ClipboardGuard::open() else { return };
        if unsafe { GetClipboardSequenceNumber() } != sequence { return; }
        match unsafe { SetClipboardData(CF_DIB.0 as u32, Some(HANDLE(global.0))) } {
            // The system owns the memory now.
            Ok(_) => std::mem::forget(global),
            Err(error) => log::warn!("Failed to add the clipboard bitmap: {error}"),
        }
    });
    if let Err(error) = worker {
        log::warn!("Failed to start the clipboard bitmap worker: {error}");
    }
}

/// Bytes in a 24-bit bottom-up CF_DIB of this size, header included.
fn dib_len(width: u32, height: u32) -> Option<usize> {
    let row = width.checked_mul(3)?.checked_next_multiple_of(4)?;
    usize::try_from(row.checked_mul(height)?).ok()?.checked_add(40)
}

/// Writes `pixels` as a 24-bit CF_DIB (BITMAPINFOHEADER, then bottom-up BGR
/// rows padded to four bytes) into `out`, which holds `dib_len` bytes.
/// Transparent pixels are laid over white: the format has no alpha.
fn write_dib(pixels: &image::RgbaImage, out: &mut [u8]) {
    let (width, height) = pixels.dimensions();
    let row = (width as usize * 3).next_multiple_of(4);
    let (header, rows) = out.split_at_mut(40);
    header[0..4].copy_from_slice(&40u32.to_le_bytes());
    header[4..8].copy_from_slice(&(width as i32).to_le_bytes());
    header[8..12].copy_from_slice(&(height as i32).to_le_bytes());
    header[12..14].copy_from_slice(&1u16.to_le_bytes());
    header[14..16].copy_from_slice(&24u16.to_le_bytes());
    header[16..20].copy_from_slice(&0u32.to_le_bytes()); // BI_RGB
    header[20..24].copy_from_slice(&((row * height as usize) as u32).to_le_bytes());
    header[24..40].fill(0);
    let over_white = |v: u8, a: u8| (255 - ((255 - u16::from(v)) * u16::from(a) + 127) / 255) as u8;
    for (source, target) in pixels.as_raw().chunks_exact(width as usize * 4).zip(rows.chunks_exact_mut(row).rev()) {
        for (rgba, bgr) in source.chunks_exact(4).zip(target.chunks_exact_mut(3)) {
            let a = rgba[3];
            bgr.copy_from_slice(&[over_white(rgba[2], a), over_white(rgba[1], a), over_white(rgba[0], a)]);
        }
        target[width as usize * 3..].fill(0);
    }
}

#[cfg(test)]
#[test]
fn legacy_clipboard_bitmap_has_bottom_up_bgr_rows_and_padding() {
    let pixels = image::RgbaImage::from_raw(1, 2, vec![1, 2, 3, 255, 100, 50, 0, 0]).unwrap();
    let mut dib = vec![0; dib_len(1, 2).unwrap()];
    write_dib(&pixels, &mut dib);
    assert_eq!(&dib[40..], &[255, 255, 255, 0, 3, 2, 1, 0]);
    let bmp = dib_to_bmp(&dib).unwrap();
    let decoded = image::load_from_memory_with_format(&bmp, image::ImageFormat::Bmp).unwrap().into_rgb8();
    assert_eq!(decoded.as_raw(), &[1, 2, 3, 255, 255, 255]);
}

fn convert_to_png(bytes: &[u8], format: ImageFormat) -> Option<Vec<u8>> {
    let img_format = gpui_to_image_format(format)?;
    let image = image::load_from_memory_with_format(bytes, img_format)
        .map_err(|e| log::warn!("Failed to decode image for PNG conversion: {e}"))
        .ok()?;
    let mut buf = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
        .map_err(|e| log::warn!("Failed to encode PNG: {e}"))
        .ok()?;
    Some(buf)
}

fn read_string() -> Option<ClipboardEntry> {
    let text = get_clipboard_string(CF_UNICODETEXT.0 as u32)?;
    let metadata = read_clipboard_metadata(&text);
    let html = read_clipboard_html();
    Some(ClipboardEntry::String(ClipboardString { text, metadata, html }))
}

/// quiet.md: the `HTML Format` payload as text, header included, up to its
/// NUL. Invalid UTF-8 is replaced; the app reads the page after the header,
/// not the byte offsets, so that shifts nothing it relies on.
fn read_clipboard_html() -> Option<String> {
    if unsafe { IsClipboardFormatAvailable(*CLIPBOARD_HTML_FORMAT) }.is_err() {
        return None;
    }
    let locked = get_clipboard_data(*CLIPBOARD_HTML_FORMAT)?;
    let bytes = locked.as_bytes();
    let bytes = &bytes[..bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len())];
    (!bytes.is_empty()).then(|| String::from_utf8_lossy(bytes).into_owned())
}

fn read_clipboard_metadata(text: &str) -> Option<String> {
    let locked = get_clipboard_data(*CLIPBOARD_HASH_FORMAT)?;
    let hash_bytes: [u8; 8] = locked.as_bytes().get(..8)?.try_into().ok()?;
    let hash = u64::from_ne_bytes(hash_bytes);
    if hash != ClipboardString::text_hash(text) {
        return None;
    }
    get_clipboard_string(*CLIPBOARD_METADATA_FORMAT)
}

fn read_image(format: u32) -> Option<ClipboardEntry> {
    let locked = get_clipboard_data(format)?;
    let (bytes, image_format) = if format == CF_DIB.0 as u32 {
        (convert_dib_to_bmp(locked.as_bytes())?, ImageFormat::Bmp)
    } else {
        let image_format = *IMAGE_FORMATS_MAP.get(&format)?;
        (locked.as_bytes().to_vec(), image_format)
    };
    let id = hash(&bytes);
    Some(ClipboardEntry::Image(Image {
        format: image_format,
        bytes,
        id,
    }))
}

fn read_files() -> Option<ClipboardEntry> {
    let locked = get_clipboard_data(CF_HDROP.0 as u32)?;
    let hdrop = HDROP(locked.ptr as *mut _);
    let mut filenames = Vec::new();
    with_file_names(hdrop, |name| filenames.push(std::path::PathBuf::from(name)));
    Some(ClipboardEntry::ExternalPaths(ExternalPaths(
        filenames.into(),
    )))
}

/// DIB is BMP without the 14-byte BITMAPFILEHEADER. Prepend one.
fn convert_dib_to_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() < 40 {
        return None;
    }

    let header_size = u32::from_le_bytes(dib[0..4].try_into().ok()?);
    let bit_count = u16::from_le_bytes(dib[14..16].try_into().ok()?);
    let compression = u32::from_le_bytes(dib[16..20].try_into().ok()?);

    let color_table_size = if bit_count <= 8 {
        let colors_used = u32::from_le_bytes(dib[32..36].try_into().ok()?);
        (if colors_used == 0 {
            1u32 << bit_count
        } else {
            colors_used
        }) * 4
    } else if compression == 3 {
        12 // BI_BITFIELDS
    } else {
        0
    };

    let pixel_offset = 14 + header_size + color_table_size;
    let file_size = 14 + dib.len() as u32;

    let mut bmp = Vec::with_capacity(file_size as usize);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&file_size.to_le_bytes());
    bmp.extend_from_slice(&[0u8; 4]); // reserved
    bmp.extend_from_slice(&pixel_offset.to_le_bytes());
    bmp.extend_from_slice(dib);
    Some(bmp)
}

fn log_unsupported_clipboard_formats() {
    let count = unsafe { CountClipboardFormats() };
    let mut format = 0;
    for _ in 0..count {
        format = unsafe { EnumClipboardFormats(format) };
        let mut buffer = [0u16; 64];
        unsafe { GetClipboardFormatNameW(format, &mut buffer) };
        let format_name = String::from_utf16_lossy(&buffer);
        log::warn!(
            "Try to paste with unsupported clipboard format: {}, {}.",
            format,
            format_name
        );
    }
}

fn gpui_to_image_format(value: ImageFormat) -> Option<image::ImageFormat> {
    match value {
        ImageFormat::Png => Some(image::ImageFormat::Png),
        ImageFormat::Jpeg => Some(image::ImageFormat::Jpeg),
        ImageFormat::Webp => Some(image::ImageFormat::WebP),
        ImageFormat::Gif => Some(image::ImageFormat::Gif),
        ImageFormat::Bmp => Some(image::ImageFormat::Bmp),
        ImageFormat::Tiff => Some(image::ImageFormat::Tiff),
        other => {
            log::warn!("No image crate equivalent for format: {other:?}");
            None
        }
    }
}

struct ClipboardGuard;

impl ClipboardGuard {
    fn open() -> Option<Self> {
        match unsafe { OpenClipboard(None) } {
            Ok(()) => Some(Self),
            Err(e) => {
                log::error!("Failed to open clipboard: {e}");
                None
            }
        }
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        if let Err(e) = unsafe { CloseClipboard() } {
            log::error!("Failed to close clipboard: {e}");
        }
    }
}

struct LockedGlobal {
    global: HGLOBAL,
    ptr: *const u8,
    size: usize,
}

impl LockedGlobal {
    fn lock(global: HGLOBAL) -> Option<Self> {
        let size = unsafe { GlobalSize(global) };
        let ptr = unsafe { GlobalLock(global) };
        if ptr.is_null() {
            return None;
        }
        Some(Self {
            global,
            ptr: ptr as *const u8,
            size,
        })
    }

    fn as_bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.size) }
    }
}

impl Drop for LockedGlobal {
    fn drop(&mut self) {
        unsafe { GlobalUnlock(self.global).ok() };
    }
}
