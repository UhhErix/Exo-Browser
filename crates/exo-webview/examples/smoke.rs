//! Minimal smoke example: opens a Win32 window and one WebView2 page on https://example.com,
//! printing the engine events. Compile-only check target; run it interactively on a desktop.

use std::cell::RefCell;
use std::rc::Rc;

use exo_webview::{Engine, EngineConfig, Event, Sink};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, PostQuitMessage,
    RegisterClassW, ShowWindow, TranslateMessage, CW_USEDEFAULT, MSG, SW_SHOW, WM_DESTROY,
    WNDCLASSW, WS_OVERLAPPEDWINDOW,
};
use windows::core::w;

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_DESTROY {
        // SAFETY: posts WM_QUIT to this thread's message queue.
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    // SAFETY: forwards the message to the default window procedure.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn main() -> Result<(), String> {
    exo_webview::init_ui_thread()?;
    println!("WebView2 runtime: {:?}", exo_webview::runtime_version());

    // SAFETY: GetModuleHandleW with no name returns this module's handle.
    let hinstance = unsafe { GetModuleHandleW(None) }
        .map(|module| HINSTANCE(module.0))
        .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
    let class = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance,
        lpszClassName: w!("ExoWebviewSmoke"),
        ..Default::default()
    };
    // SAFETY: class is a valid WNDCLASSW for the lifetime of the call.
    let atom = unsafe { RegisterClassW(&class) };
    if atom == 0 {
        return Err("RegisterClassW failed".into());
    }
    // SAFETY: class name is a static wide string; parent and menu are NULL.
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("ExoWebviewSmoke"),
            w!("Exo WebView2 smoke"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1100,
            760,
            None,
            None,
            Some(hinstance),
            None,
        )
    }
    .map_err(|e| format!("CreateWindowExW failed: {e}"))?;
    // SAFETY: hwnd is a live window created above.
    let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };

    let inbox = Rc::new(RefCell::new(Vec::<Event>::new()));
    let sink_inbox = inbox.clone();
    let sink: Sink = Rc::new(move |event| {
        println!("event: {event:?}");
        let done = matches!(
            event,
            Event::Navigated { .. }
                | Event::CreateFailed { .. }
                | Event::EngineFailed { .. }
        );
        sink_inbox.borrow_mut().push(event);
        if done {
            // SAFETY: posts WM_QUIT to this thread's message queue.
            unsafe { PostQuitMessage(0) };
        }
    });

    let config = EngineConfig {
        user_data_dir: std::env::temp_dir().join("exo-webview-smoke"),
        profile: "Default".into(),
        private: false,
        extra_args: None,
        extensions: Vec::new(),
    };
    let engine = Engine::new(config, sink, None);
    let _tab = engine.create_tab(hwnd.0 as isize, "https://example.com/");

    let mut msg = MSG::default();
    loop {
        // SAFETY: msg is a valid out pointer; message loop runs on the UI thread.
        let result = unsafe { GetMessageW(&mut msg, None, 0, 0) }.0;
        if result == 0 {
            break;
        }
        if result < 0 {
            return Err("GetMessageW failed".into());
        }
        // SAFETY: msg was filled by GetMessageW.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    drop(engine);
    println!("smoke finished with {} events", inbox.borrow().len());
    Ok(())
}
