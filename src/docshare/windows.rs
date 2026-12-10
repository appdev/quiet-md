use crate::app::Workspace;
use crate::settings::tr;
use gpui::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::RefCell, sync::Arc};
use windows::{
    ApplicationModel::DataTransfer::{DataPackage, DataPackageOperation, DataRequestedEventArgs, DataTransferManager},
    Foundation::TypedEventHandler,
    Storage::Streams::{DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference},
    Win32::{Foundation::HWND, UI::Shell::IDataTransferManagerInterop},
    core::{HSTRING, factory},
};

thread_local! {
    static REQUEST: RefCell<Option<(DataTransferManager, i64)>> = const { RefCell::new(None) };
}

fn share_data(
    window: &Window, title: HSTRING, mut set_data: impl FnMut(&DataPackage) -> windows::core::Result<()> + Send + 'static,
) -> anyhow::Result<()> {
    let handle = HasWindowHandle::window_handle(window).map_err(|error| anyhow::anyhow!("{error:?}"))?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else { anyhow::bail!("Win32 share window required") };
    let hwnd = HWND(handle.hwnd.get() as *mut _);
    let interop = factory::<DataTransferManager, IDataTransferManagerInterop>()?;
    let manager: DataTransferManager = unsafe { interop.GetForWindow(hwnd)? };
    REQUEST.with_borrow_mut(|old| {
        if let Some((manager, token)) = old.take() { let _ = manager.RemoveDataRequested(token); }
        let token = manager.DataRequested(&TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(move |_, args| {
            let data = args.ok()?.Request()?.Data()?;
            data.Properties()?.SetTitle(&title)?;
            data.SetRequestedOperation(DataPackageOperation::Copy)?;
            set_data(&data)
        }))?;
        if let Err(error) = unsafe { interop.ShowShareUIForWindow(hwnd) } {
            let _ = manager.RemoveDataRequested(token);
            return Err(error);
        }
        *old = Some((manager, token));
        Ok(())
    })?;
    Ok(())
}

impl Workspace {
    pub(super) fn share_windows_text(&mut self, window: &Window, title: String, text: String, cx: &mut Context<Self>) {
        let text = HSTRING::from(text);
        if let Err(error) = share_data(window, HSTRING::from(title), move |data| data.SetText(&text)) {
            log::warn!("Windows share sheet: {error:#}");
            self.show_toast_kind(crate::ui::ToastKind::Error, tr("无法分享笔记", "Could not share note"), cx);
        }
    }

    pub(super) fn share_windows_image(&mut self, window: &Window, title: String, image: Arc<Image>, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let result = async {
                let stream = InMemoryRandomAccessStream::new()?;
                let writer = DataWriter::CreateDataWriter(&stream)?;
                writer.WriteBytes(&image.bytes)?;
                writer.StoreAsync()?.await?;
                writer.DetachStream()?;
                stream.Seek(0)?;
                let bitmap = RandomAccessStreamReference::CreateFromStream(&stream)?;
                cx.update(|window, _| share_data(window, HSTRING::from(title), move |data| data.SetBitmap(&bitmap)))?
            }.await;
            if let Err(error) = result {
                log::warn!("Windows share sheet: {error:#}");
                let _ = this.update(cx, |w, cx| {
                    w.show_toast_kind(crate::ui::ToastKind::Error, tr("无法分享图片", "Could not share image"), cx);
                });
            }
        }).detach();
    }
}
