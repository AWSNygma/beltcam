//! Opening and saving files on desktop and in the browser.
//!
//! Dialogs run off the UI thread (a thread on desktop, a future in the browser). Results come
//! back through [`FileIo::poll`], tagged with the `purpose` the caller gave, so pages can tell
//! their own results apart.

use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct OpenedFile {
    pub purpose: &'static str,
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Default)]
pub struct FileIo {
    inbox: Arc<Mutex<Vec<OpenedFile>>>,
}

impl FileIo {
    /// Shows an open dialog. `filters` is a list of (label, extensions).
    pub fn open(&self, ctx: &egui::Context, purpose: &'static str, filters: &[(&str, &[&str])]) {
        let mut dialog = rfd::AsyncFileDialog::new();
        for (label, exts) in filters {
            dialog = dialog.add_filter(*label, exts);
        }
        let inbox = self.inbox.clone();
        let ctx = ctx.clone();
        spawn(async move {
            if let Some(handle) = dialog.pick_file().await {
                let bytes = handle.read().await;
                let name = handle.file_name();
                if let Ok(mut q) = inbox.lock() {
                    q.push(OpenedFile { purpose, name, bytes });
                }
                ctx.request_repaint();
            }
        });
    }

    /// Shows a save dialog (desktop) or downloads the file straight away (browser).
    pub fn save(&self, file_name: &str, bytes: Vec<u8>) {
        #[cfg(target_arch = "wasm32")]
        {
            if let Err(e) = download(file_name, &bytes) {
                web_sys::console::error_1(&e);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dialog = rfd::AsyncFileDialog::new().set_file_name(file_name);
            spawn(async move {
                if let Some(handle) = dialog.save_file().await {
                    let _ = handle.write(&bytes).await;
                }
            });
        }
    }

    /// Takes the files opened for `purpose` since the last call.
    pub fn take(&self, purpose: &str) -> Vec<OpenedFile> {
        let Ok(mut q) = self.inbox.lock() else { return Vec::new() };
        let (mine, rest): (Vec<_>, Vec<_>) = q.drain(..).partition(|f| f.purpose == purpose);
        *q = rest;
        mine
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn(fut: impl std::future::Future<Output = ()> + Send + 'static) {
    std::thread::spawn(move || pollster::block_on(fut));
}

#[cfg(target_arch = "wasm32")]
fn spawn(fut: impl std::future::Future<Output = ()> + 'static) {
    wasm_bindgen_futures::spawn_local(fut);
}

/// Browser download: a Blob behind a temporary `<a download>` link that is clicked at once.
#[cfg(target_arch = "wasm32")]
fn download(file_name: &str, bytes: &[u8]) -> Result<(), wasm_bindgen::JsValue> {
    use wasm_bindgen::JsCast as _;
    let array = js_sys::Uint8Array::from(bytes);
    let parts = js_sys::Array::of1(&array);
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("application/octet-stream");
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)?;
    let document = web_sys::window().and_then(|w| w.document()).ok_or("no document")?;
    let a: web_sys::HtmlAnchorElement = document.create_element("a")?.dyn_into()?;
    a.set_href(&url);
    a.set_download(file_name);
    a.click();
    web_sys::Url::revoke_object_url(&url)?;
    Ok(())
}
