use crate::printing::{native, parent_of};
use core_graphics::geometry::{CGPoint, CGRect, CGSize};
use gpui::*;
use objc::rc::StrongPtr;
use objc::runtime::{BOOL, NO, Object};
use objc::{class, msg_send, sel, sel_impl};
use std::cell::RefCell;

thread_local! {
    static PICKER: RefCell<Option<StrongPtr>> = const { RefCell::new(None) };
}

pub(super) fn share_text(window: &Window, bounds: Bounds<Pixels>, text: &str) {
    // Called by the document window on AppKit's main thread.
    unsafe { show_picker(window, bounds, native::ns_string(text)); }
}

pub(super) fn share_image(window: &Window, bounds: Bounds<Pixels>, image: &Image) {
    unsafe {
        let data: *mut Object = msg_send![class!(NSData), dataWithBytes: image.bytes.as_ptr() length: image.bytes.len()];
        let ns_image: *mut Object = msg_send![class!(NSImage), alloc];
        let ns_image: *mut Object = msg_send![ns_image, initWithData: data];
        if !ns_image.is_null() {
            show_picker(window, bounds, ns_image);
            let _: () = msg_send![ns_image, release];
        }
    }
}

unsafe fn show_picker(window: &Window, bounds: Bounds<Pixels>, item: *mut Object) {
    let view = parent_of(window) as *mut Object;
    if view.is_null() || item.is_null() { return; }
    unsafe {
        let flipped: BOOL = msg_send![view, isFlipped];
        let view_bounds: CGRect = msg_send![view, bounds];
        let y = if flipped == NO { view_bounds.size.height - f64::from(bounds.bottom()) } else { f64::from(bounds.top()) };
        let at = CGRect::new(&CGPoint::new(f64::from(bounds.left()), y), &CGSize::new(f64::from(bounds.size.width), f64::from(bounds.size.height)));
        let items: *mut Object = msg_send![class!(NSArray), arrayWithObject: item];
        let picker: *mut Object = msg_send![class!(NSSharingServicePicker), alloc];
        let picker: *mut Object = msg_send![picker, initWithItems: items];
        let _: () = msg_send![picker, showRelativeToRect: at ofView: view preferredEdge: 3usize]; // NSRectEdgeMaxY
        PICKER.with_borrow_mut(|p| *p = (!picker.is_null()).then(|| StrongPtr::new(picker)));
    }
}
