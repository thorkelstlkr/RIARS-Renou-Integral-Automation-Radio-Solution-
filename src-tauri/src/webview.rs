//! The window's WebView2 on Windows: when the process that draws the page dies (out of
//! memory, a crash), the window goes black while the station plays on. Reload the page
//! then, so the operator gets the interface back. The engine and the stream live in Rust
//! and never notice.

#[cfg(windows)]
pub fn reload_when_it_dies(window: &tauri::WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE,
    };
    use webview2_com::ProcessFailedEventHandler;

    let result = window.with_webview(|webview| {
        let handler = ProcessFailedEventHandler::create(Box::new(|sender, args| {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            if let Some(args) = args {
                // SAFETY: a valid out pointer to a plain integer.
                unsafe { args.ProcessFailedKind(&mut kind)? };
            }
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                log::warn!("The window's page stopped (WebView2 render process exited); reloading it");
                if let Some(webview) = sender {
                    // SAFETY: called on the UI thread that owns the WebView2, as events are.
                    unsafe { webview.Reload()? };
                }
            } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE {
                // It may only be busy: reloading would throw away what the operator was doing.
                log::warn!("The window's page is not responding (WebView2)");
            } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                log::error!("WebView2 itself stopped: restart RIARS to get the window back");
            } else {
                log::warn!("A WebView2 helper process failed ({}); WebView2 starts it again", kind.0);
            }
            Ok(())
        }));
        let mut token = 0i64;
        // SAFETY: the controller and its WebView2 belong to this window and outlive the call.
        let added = unsafe { webview.controller().CoreWebView2().and_then(|core| core.add_ProcessFailed(&handler, &mut token)) };
        if let Err(e) = added {
            log::warn!("Cannot watch the window's WebView2: {e}");
        }
    });
    if let Err(e) = result {
        log::warn!("Cannot reach the window's WebView2: {e}");
    }
}

/// Other systems draw the window another way: nothing to watch.
#[cfg(not(windows))]
pub fn reload_when_it_dies(_window: &tauri::WebviewWindow) {}
