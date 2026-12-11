use std::sync::Arc;

use ch_app::App;
use tauri::{
    Manager, Webview,
    webview::{PermissionKind, PermissionResponse},
};

use crate::cached_media::trusted_window;

pub(crate) fn permission(webview: Webview, kind: PermissionKind) -> PermissionResponse {
    match kind {
        PermissionKind::Microphone => {
            // Only the visible, focused local app window can request a microphone.
            let allowed = webview.label() == "main"
                && webview.window().label() == "main"
                && webview.get_webview_window("main").is_some_and(|window| {
                    trusted_window(&window)
                        && window.is_visible().unwrap_or(false)
                        && window.is_focused().unwrap_or(false)
                        && !window.is_minimized().unwrap_or(true)
                        && window
                            .try_state::<Arc<App>>()
                            .is_some_and(|app| app.can_capture_voice())
                });
            if allowed {
                PermissionResponse::Allow
            } else {
                PermissionResponse::Deny
            }
        }
        PermissionKind::Camera | PermissionKind::DisplayCapture => PermissionResponse::Deny,
        _ => PermissionResponse::Default,
    }
}
