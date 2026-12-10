//! The system pasteboard beyond what GPUI reads.

/// Devtools stand-in for the pasteboard: scripted tests
/// must not touch the shared system clipboard.
#[derive(Clone, Default)]
pub struct FakeClipboard {
    pub html: Option<String>,
    pub text: String,
    pub images: Vec<gpui::Image>,
}

pub static FAKE_CLIPBOARD: std::sync::Mutex<Option<FakeClipboard>> = std::sync::Mutex::new(None);

/// The HTML other apps copied beside the text, `item` as read from the
/// clipboard. macOS: the `public.html` flavor of the general pasteboard, or
/// the older `Apple HTML pasteboard type` some apps still write (gpui reads
/// only plain text and images there).
#[cfg(target_os = "macos")]
pub fn clipboard_html(_item: Option<&gpui::ClipboardItem>) -> Option<String> {
    use objc::runtime::Object;
    use objc::{class, msg_send, sel, sel_impl};
    unsafe {
        let pb: *mut Object = msg_send![class!(NSPasteboard), generalPasteboard];
        ["public.html", "Apple HTML pasteboard type"].into_iter().find_map(|t| {
            let ty: *mut Object = msg_send![class!(NSString), alloc];
            let ty: *mut Object = msg_send![ty,
                initWithBytes: t.as_ptr()
                length: t.len()
                encoding: 4usize]; // NSUTF8StringEncoding
            let s: *mut Object = msg_send![pb, stringForType: ty];
            let _: () = msg_send![ty, release];
            if s.is_null() {
                return None;
            }
            let p: *const std::os::raw::c_char = msg_send![s, UTF8String];
            (!p.is_null()).then(|| std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()).filter(|h| !h.trim().is_empty())
        })
    }
}

/// Windows: `HTML Format` (CF_HTML), the page after its header; Linux: the `text/html`
/// target (X11 and Wayland). The vendored gpui reads them with the text.
#[cfg(not(target_os = "macos"))]
pub fn clipboard_html(item: Option<&gpui::ClipboardItem>) -> Option<String> {
    let html = item?.entries().iter().find_map(|e| match e {
        gpui::ClipboardEntry::String(s) => s.html.as_deref(),
        _ => None,
    })?;
    Some(fdl_core::clip_html::cf_html_page(html)).filter(|h| !h.trim().is_empty())
}

/// The page the copied HTML came from, when the browser says (#626): Windows' CF_HTML header's
/// `SourceURL`, Chrome's `org.chromium.source-url` on macOS. Pictures copied with it are fetched
/// with it as the Referer, as the browser did (sites that refuse other people's pages, WordPress
/// ones among them, answer 404 without).
#[cfg(target_os = "macos")]
pub fn clipboard_source_url(_item: Option<&gpui::ClipboardItem>) -> Option<String> {
    use objc::runtime::Object;
    use objc::{class, msg_send, sel, sel_impl};
    let t = "org.chromium.source-url";
    unsafe {
        let pb: *mut Object = msg_send![class!(NSPasteboard), generalPasteboard];
        let ty: *mut Object = msg_send![class!(NSString), alloc];
        let ty: *mut Object = msg_send![ty, initWithBytes: t.as_ptr() length: t.len() encoding: 4usize];
        let s: *mut Object = msg_send![pb, stringForType: ty];
        let _: () = msg_send![ty, release];
        if s.is_null() { return None }
        let p: *const std::os::raw::c_char = msg_send![s, UTF8String];
        if p.is_null() { return None }
        web_page(&std::ffi::CStr::from_ptr(p).to_string_lossy())
    }
}

#[cfg(not(target_os = "macos"))]
pub fn clipboard_source_url(item: Option<&gpui::ClipboardItem>) -> Option<String> {
    let html = item?.entries().iter().find_map(|e| match e {
        gpui::ClipboardEntry::String(s) => s.html.as_deref(),
        _ => None,
    })?;
    fdl_core::clip_html::cf_html_source(html).as_deref().and_then(web_page)
}

/// An `http(s)` address, trimmed.
fn web_page(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches('\0');
    (s.starts_with("http://") || s.starts_with("https://")).then(|| s.to_string())
}

/// Our copy for the clipboard: the text, the blocks as DocxXML for pasting
/// back here and as HTML for Word, browsers and online documents (Feishu
/// pastes the HTML): CF_HTML on Windows, a page elsewhere (`public.html`,
/// `text/html`). A copy of pictures alone is the picture itself instead of
/// HTML: chat inputs (豆包, WorkBuddy) paste images, not HTML, and Feishu's
/// chat input takes an HTML picture as nothing. Not with text: WeChat would
/// send the picture and drop the text.
pub fn copied(text: String, xml: String, blocks: &[fdl_core::model::Block]) -> gpui::ClipboardItem {
    use fdl_core::clip_html::{blocks_to_html, cf_html, html_page};
    let dir = crate::store::Store::active_dir();
    let s = gpui::ClipboardString::new(text).with_json_metadata(xml);
    if let Some((bytes, mime)) = fdl_core::clip_html::picture_only(blocks, &dir) {
        let format = match mime { "image/png" => gpui::ImageFormat::Png, "image/jpeg" => gpui::ImageFormat::Jpeg, "image/gif" => gpui::ImageFormat::Gif, "image/webp" => gpui::ImageFormat::Webp, _ => gpui::ImageFormat::Bmp };
        let entries = vec![gpui::ClipboardEntry::String(s), gpui::ClipboardEntry::Image(gpui::Image::from_bytes(format, bytes))];
        return gpui::ClipboardItem { entries };
    }
    let html = blocks_to_html(blocks, &dir);
    let html = if cfg!(target_os = "windows") { cf_html(&html) } else { html_page(&html) };
    let entries = vec![gpui::ClipboardEntry::String(s.with_html(html))];
    gpui::ClipboardItem { entries }
}
