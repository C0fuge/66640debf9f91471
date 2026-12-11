//! The original GTK file-drop event is the only source of file paths here.
use crate::cached_media::trusted_window;
use ch_app::{App, NativeDropBounds};
use serde_json::{Value, json};
use std::sync::Arc;
use tauri::{
    DragDropEvent, Emitter, Manager, Webview, WebviewWindow, Window, WindowEvent,
    webview::{PageLoadEvent, PageLoadPayload},
};

fn trusted_app(window: &WebviewWindow) -> Option<Arc<App>> {
    if !trusted_window(window) {
        return None;
    }
    window
        .try_state::<Arc<App>>()
        .map(|state| state.inner().clone())
}
fn available(window: &WebviewWindow) -> bool {
    window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(true)
}

#[tauri::command]
pub(crate) fn native_file_drop_document(window: WebviewWindow) -> Option<String> {
    trusted_app(&window)?.native_file_drop_document()
}

#[tauri::command]
pub(crate) async fn arm_native_file_drop(
    window: WebviewWindow,
    document_id: String,
    thread: Value,
    session_id: String,
    view_id: String,
    sequence: u64,
    bounds: NativeDropBounds,
) -> bool {
    let Some(app) = trusted_app(&window).filter(|_| available(&window)) else {
        return false;
    };
    app.arm_native_file_drop(&document_id, thread, session_id, view_id, sequence, bounds)
        .await
}

#[tauri::command]
pub(crate) fn disarm_native_file_drop(
    window: WebviewWindow,
    document_id: String,
    view_id: String,
    sequence: u64,
) -> bool {
    trusted_app(&window)
        .is_some_and(|app| app.disarm_native_file_drop(&document_id, &view_id, sequence))
}

#[tauri::command]
pub(crate) async fn stage_native_file_drop(
    window: WebviewWindow,
    document_id: String,
    thread: Value,
    session_id: String,
    view_id: String,
    drop_id: String,
    request_key: String,
) -> Value {
    let Some(app) = trusted_app(&window).filter(|_| available(&window)) else {
        return json!({"ok":false,"error":{"code":"unavailable","message":"The desktop window is unavailable."}});
    };
    app.stage_native_file_drop(
        &document_id,
        thread,
        session_id,
        view_id,
        drop_id,
        request_key,
    )
    .await
}

#[tauri::command]
pub(crate) fn discard_native_file_drop_batch(
    window: WebviewWindow,
    document_id: String,
    view_id: String,
    batch_id: String,
) -> bool {
    trusted_app(&window)
        .is_some_and(|app| app.discard_native_file_drop_batch(&document_id, &view_id, &batch_id))
}

pub(crate) fn page_load(webview: &Webview, page: &PageLoadPayload<'_>) {
    if webview.label() == "main"
        && webview.window().label() == "main"
        && matches!(page.event(), PageLoadEvent::Started)
        && let Some(app) = webview.try_state::<Arc<App>>()
    {
        app.reset_native_file_drop(true);
    }
}

pub(crate) fn window_event(window: &Window, event: &WindowEvent) {
    if window.label() != "main" {
        return;
    }
    let Some(app) = window.try_state::<Arc<App>>() else {
        return;
    };
    if let WindowEvent::DragDrop(event) = event {
        let Some(main) = window
            .get_webview_window("main")
            .filter(|main| trusted_window(main) && available(main))
        else {
            app.leave_native_file_drop();
            return;
        };
        match event {
            DragDropEvent::Enter { .. } => app.enter_native_file_drop(),
            DragDropEvent::Drop { paths, position } => {
                // The pinned Linux Wry handler supplies GDK widget coordinates. The
                // runtime wraps them in PhysicalPosition without adjusting for scale.
                let events = app.capture_native_file_drop(paths, position.x, position.y);
                for event in events {
                    let _ = main.emit_to(
                        tauri::EventTarget::webview_window("main"),
                        "native-file-drop",
                        event,
                    );
                }
            }
            DragDropEvent::Leave => app.leave_native_file_drop(),
            _ => {}
        }
        return;
    }
    match event {
        WindowEvent::CloseRequested { .. } | WindowEvent::ScaleFactorChanged { .. } => {
            app.reset_native_file_drop(false);
        }
        WindowEvent::Destroyed => app.reset_native_file_drop(true),
        _ => {}
    }
}
