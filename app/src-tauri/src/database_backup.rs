use crate::{RendererLifetime, cached_media::trusted_window, native_file_drop::available};
use ch_app::App;
use serde_json::Value;
use std::sync::{Arc, PoisonError};
use tauri::{State, WebviewWindow};

#[tauri::command]
pub(crate) async fn database_backup_request(
    raw: String,
    window: WebviewWindow,
    app: State<'_, Arc<App>>,
    renderer: State<'_, RendererLifetime>,
) -> Result<Value, ()> {
    let document = renderer
        .import
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    if !trusted_window(&window) || !available(&window) {
        return Err(());
    }
    Ok(app
        .database_backup_request(raw, renderer.caller.clone(), document)
        .await)
}
