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
