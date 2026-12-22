//! Window chrome while reading: the macOS traffic lights (close / minimise /
//! zoom) fade out with the reader's own controls and come back on mouse move,
//! so nothing floats over the page. No-op on other platforms (they draw their
//! own controls, which the reader already hides).

/// Show or hide the native window buttons. Restores them when `visible`.
#[tauri::command]
pub fn window_buttons(window: tauri::WebviewWindow, visible: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let w = window.clone();
        window
            .run_on_main_thread(move || {
                use objc2_app_kit::{NSWindow, NSWindowButton};
                let Ok(ptr) = w.ns_window() else { return };
                // SAFETY: Tauri hands out the live NSWindow of this webview window,
                // and we are on the main thread (AppKit's requirement).
                let ns: &NSWindow = unsafe { &*(ptr as *const NSWindow) };
                for b in [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton] {
                    if let Some(btn) = ns.standardWindowButton(b) {
                        btn.setHidden(!visible);
                    }
                }
            })
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (window, visible);
    Ok(())
}

/// Bench/automation runs must not flash windows on the developer's screen or
/// steal focus. The window stays "visible" to WebKit (so rAF and
/// visibilityState behave like a real window) but is fully transparent,
/// click-through, and the app never activates or shows in the Dock.
/// Opt out with `BS_BENCH_VISIBLE=1` (e.g. for real-display perf numbers).
pub fn background_window(window: &tauri::WebviewWindow) {
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::NSWindow;
        if let Ok(ptr) = window.ns_window() {
            let ns: &NSWindow = unsafe { &*(ptr as *const NSWindow) };
            ns.setAlphaValue(0.0);
            ns.setIgnoresMouseEvents(true);
            ns.setHasShadow(false);
            ns.orderFrontRegardless();
        }
        // WebKit pauses timers/rAF of pages whose window it thinks is occluded; an
        // invisible window sometimes counts as occluded (depends on what else is on
        // screen), which stalled bench probes at random points. Opt out.
        let _ = window.with_webview(|wv| unsafe {
            use objc2::runtime::{AnyObject, Bool, Sel};
            use objc2::{msg_send, sel};
            let view = wv.inner() as *mut AnyObject;
            let s: Sel = sel!(_setWindowOcclusionDetectionEnabled:);
            let ok: Bool = msg_send![view, respondsToSelector: s];
            if ok.as_bool() {
                let _: () = msg_send![view, _setWindowOcclusionDetectionEnabled: Bool::NO];
            } else {
                eprintln!("[bench] WKWebView has no occlusion-detection switch");
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window.set_skip_taskbar(true);
        let _ = window.set_position(tauri::PhysicalPosition::new(-20000, -20000));
        let _ = window.show();
    }
}

/// Screenshot of the page itself (bench/shots.py). Uses WKWebView's own
/// snapshot, so it works while the bench window is transparent and never
/// appears on the developer's screen. Writes a PNG to `path`.
#[tauri::command]
pub async fn shot_capture(window: tauri::WebviewWindow, path: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = std::sync::mpsc::channel::<Result<Vec<u8>, String>>();
        window
            .with_webview(move |wv| {
                use block2::RcBlock;
                use objc2_app_kit::NSImage;
                use objc2_foundation::NSError;
                use objc2_web_kit::WKWebView;
                let view: &WKWebView = unsafe { &*(wv.inner() as *const WKWebView) };
                let tx = tx.clone();
                let block = RcBlock::new(move |img: *mut NSImage, err: *mut NSError| {
                    let r = match unsafe { img.as_ref() } {
                        Some(img) => img.TIFFRepresentation().map(|d| d.to_vec()).ok_or_else(|| "no TIFF data".to_string()),
                        None => Err(unsafe { err.as_ref() }.map(|e| e.localizedDescription().to_string()).unwrap_or_else(|| "snapshot failed".into())),
                    };
                    let _ = tx.send(r);
                });
                unsafe { view.takeSnapshotWithConfiguration_completionHandler(None, &block) };
            })
            .map_err(|e| e.to_string())?;
        let tiff = tauri::async_runtime::spawn_blocking(move || rx.recv_timeout(std::time::Duration::from_secs(20)))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())??;
        let img = image::load_from_memory_with_format(&tiff, image::ImageFormat::Tiff).map_err(|e| e.to_string())?;
        img.save_with_format(&path, image::ImageFormat::Png).map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, path);
        Err("shot_capture is macOS-only".into())
    }
}

/// Open a link from a book in the system browser. Only after the user clicked
/// "open in browser" (reader toast); only http, https and mailto, so a book
/// cannot launch file:// paths or custom URL handlers.
#[tauri::command]
pub fn open_external(url: String) -> Result<(), String> {
    let u = url.trim();
    let lower = u.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")) {
        return Err(format!("refused: {u}"));
    }
    if u.len() > 4096 || u.chars().any(|c| c.is_control() || c == ' ') {
        return Err("refused: malformed URL".into());
    }
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("/usr/bin/open").arg(u).spawn();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", u]).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(u).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn open_external_refuses_other_schemes() {
        for u in ["file:///etc/passwd", "javascript:alert(1)", "smb://x/y", "x-apple-helpviewer://a", "https://a b", "data:text/html,x"] {
            assert!(super::open_external(u.into()).is_err(), "{u}");
        }
    }
}
