//! Placeholder backend (non-Windows, and Windows until the WebView2 backend lands): every page
//! fails to create, so the shell still runs.

use crate::{
    DownloadId, EngineConfig, Event, Hwnd, PermissionId, RequestFilter, Sink, TabId,
};
use std::cell::Cell;
use std::rc::Rc;

pub fn init_ui_thread() -> Result<(), String> { Ok(()) }
pub fn runtime_version() -> Option<String> { None }
pub fn paint_black(_hwnd: Hwnd) {}
pub fn keys_landed(_popup: u64, _page: Option<crate::TabId>) {}
pub fn page_keys_pending(_popup: u64, _page: Option<crate::TabId>) -> bool { false }
pub fn keys_dropped(_popup: u64) {}

pub struct Engine { sink: Sink, next: Cell<u64> }

impl Engine {
    pub fn new(_config: EngineConfig, sink: Sink, _filter: Option<Rc<dyn RequestFilter>>) -> Engine {
        Engine { sink, next: Cell::new(1) }
    }
    pub fn promote_preview(&self, _tab: TabId) -> bool { false }
    pub fn create_tab(&self, _parent: Hwnd, _url: &str, _preview: bool) -> TabId {
        let tab = TabId(self.next.get());
        self.next.set(tab.0 + 1);
        (self.sink)(Event::CreateFailed { tab, error: "no web engine on this platform".into() });
        tab
    }
    pub fn close_tab(&self, _tab: TabId) {}
    pub fn navigate(&self, _tab: TabId, _url: &str) {}
    pub fn back(&self, _tab: TabId) {}
    pub fn forward(&self, _tab: TabId) {}
    pub fn reload(&self, _tab: TabId) {}
    pub fn stop(&self, _tab: TabId) {}
    pub fn set_visible(&self, _tab: TabId, _visible: bool) {}
    pub fn set_unattended(&self, _tab: TabId) {}
    pub fn focus(&self, _tab: TabId) {}
    pub fn show_native_download(&self, _tab: TabId) {}
    pub fn has_native_download(&self, _tab: TabId) -> bool { false }
    pub fn has_controller(&self, _tab: TabId) -> bool { false }
    pub fn document_id(&self, _tab: TabId) -> Option<u64> { None }
    pub fn link_document(&self, _tab: TabId) -> Option<u64> { None }
    pub fn interactive_document(&self, _tab: TabId) -> Option<u64> { None }
    pub fn find_bar(&self, _tab: TabId) {}
    pub fn suspend(&self, tab: TabId) { (self.sink)(Event::Suspended { tab, ok: false }) }
    pub fn resume(&self, _tab: TabId) {}
    pub fn set_memory_low(&self, _tab: TabId, _low: bool) {}
    pub fn set_muted(&self, _tab: TabId, _muted: bool) {}
    pub fn set_zoom(&self, _tab: TabId, _factor: f64) {}
    pub fn open_devtools(&self, _tab: TabId) {}
    pub fn exec_script(&self, _tab: TabId, _js: &str) {}
    pub fn add_start_script(&self, _js: &str) {}
    pub fn clear_browsing_data(&self, _since_unix: Option<f64>) -> bool { false }
    pub fn add_cookies(&self, _cookies: &[crate::Cookie]) -> Option<usize> { Some(0) }
    pub fn cookies_waiting(&self) -> usize { 0 }
    pub fn clearing(&self) -> bool { false }
    pub fn reserve_stop_key(_on: bool) {}
    pub fn cdp(&self, _tab: TabId, _method: &str, _params: &str, done: Box<dyn FnOnce(Result<String, String>)>, _release: bool) -> bool { done(Err("no engine".into())); false }
    pub fn environment_ready(&self) -> bool { false }
    pub fn is_live(&self, _tab: TabId) -> bool { false }
    pub fn forget_cookies(&self) {}
    pub fn tab_count(&self) -> usize { 0 }
    pub fn grab(&self, _tab: TabId) -> Option<(u32, u32, Vec<u8>)> { None }
    pub fn cancel_download(&self, _id: DownloadId) {}
    pub fn pause_download(&self, _id: DownloadId) {}
    pub fn resume_download(&self, _id: DownloadId) {}
    pub fn answer_permission(&self, _request: PermissionId, _allow: bool, _remember: bool) {}
    pub fn capture_png(&self, tab: TabId) { (self.sink)(Event::Thumbnail { tab, png: Vec::new() }) }
    pub fn memory_report(&self) { (self.sink)(Event::Memory { processes: Vec::new() }) }
    pub fn set_background(&self, _rgba: [u8; 4]) {}
    pub fn set_download_folder(&self, _folder: std::path::PathBuf) {}
}
