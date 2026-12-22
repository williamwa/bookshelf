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
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window.set_skip_taskbar(true);
        let _ = window.set_position(tauri::PhysicalPosition::new(-20000, -20000));
        let _ = window.show();
    }
}
