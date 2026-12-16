use ch_app::{App, FileImportOrigin, Invalidation};
use serde_json::Value;
use std::sync::{Arc, Mutex, PoisonError};
use tauri::{Emitter, Manager, RunEvent};
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;

#[cfg(target_os = "linux")]
mod save_dialog;
#[cfg(target_os = "linux")]
mod cached_media;
#[cfg(target_os = "linux")]
mod database_backup;
mod launch;
#[cfg(target_os = "linux")]
mod tray;
#[cfg(target_os = "linux")]
mod tray_badge;
#[cfg(target_os = "linux")]
mod notifications;
#[cfg(target_os = "linux")]
mod native_file_drop;
#[cfg(target_os = "linux")]
mod recording_capture;
#[cfg(target_os = "linux")]
mod window_shortcuts;
#[cfg(target_os = "linux")]
mod window_clipboard;

#[cfg(target_os = "linux")]
#[tauri::command]
async fn take_notification_open(
    app: tauri::State<'_, Arc<App>>,
) -> Result<Option<ch_app::NotificationOpen>, ()> {
    Ok(app.take_notification_open().await)
}

struct RendererLifetime {
    caller: CancellationToken,
    import: Mutex<FileImportOrigin>,
}

#[tauri::command]
async fn core_request(raw:String, app: tauri::State<'_, Arc<App>>, renderer: tauri::State<'_, RendererLifetime>) -> Result<Value, ()> {
    let import = renderer.import.lock().unwrap_or_else(PoisonError::into_inner).clone();
    Ok(app.request_raw_with_import_origin(raw, renderer.caller.clone(), import).await)
}

fn renderer_page_load(webview: &tauri::Webview, page: &tauri::webview::PageLoadPayload<'_>) {
    if webview.label() == "main"
        && webview.window().label() == "main"
        && matches!(page.event(), tauri::webview::PageLoadEvent::Started)
        && let Some(renderer) = webview.try_state::<RendererLifetime>()
    {
        let mut origin = renderer.import.lock().unwrap_or_else(PoisonError::into_inner);
        origin.close();
        *origin = FileImportOrigin::default();
    }
}

#[tauri::command]
async fn clear_history_request(raw:String,app:tauri::State<'_ ,Arc<App>>)->Result<Value,()> {
    Ok(app.clear_history_request(raw).await)
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args == ["--help"] {
        println!("{}", launch::USAGE);
        return;
    }
    let Some(options) = launch::Options::parse(args) else {
        eprintln!("{}", launch::USAGE);
        std::process::exit(2);
    };
    let builder = tauri::Builder::default().on_page_load(|webview, page| {
        #[cfg(target_os = "linux")]
        native_file_drop::page_load(webview, page);
        renderer_page_load(webview, page);
    });
    #[cfg(target_os = "linux")]
    let builder=cached_media::register(builder);
    #[cfg(target_os = "linux")]
    let builder = builder.on_permission_request(recording_capture::permission);
    #[cfg(target_os = "linux")]
    let builder=builder.invoke_handler(tauri::generate_handler![
        core_request, clear_history_request, take_notification_open, tray::escape_to_tray, cached_media::cached_media_bytes, cached_media::copy_cached_image,
        cached_media::show_cached_media_folder, cached_media::show_account_cache_folder,
        database_backup::database_backup_request,
        native_file_drop::native_file_drop_document, native_file_drop::arm_native_file_drop, native_file_drop::disarm_native_file_drop,
        native_file_drop::stage_native_file_drop, native_file_drop::discard_native_file_drop_batch,
        native_file_drop::set_native_file_paste_focus,
    ]);
    #[cfg(not(target_os = "linux"))]
    let builder=builder.invoke_handler(tauri::generate_handler![core_request,clear_history_request]);
    #[cfg(target_os = "linux")]
    let builder = builder.on_window_event(tray::window_event)
        .on_window_event(native_file_drop::window_event);
    let mut context = tauri::generate_context!();
    if cfg!(target_os = "linux") {
        // The native tray registration check can keep the first window
        // unmapped. Other targets retain Tauri's usual initial visibility.
        for window in &mut context.config_mut().app.windows {
            if window.label == "main" {
                window.visible = false;
            }
        }
    }
    let app=builder
        .setup(move|tauri_app|{
            let plugins = match &options.plugins_dir {
                Some(path) if path.is_dir() => path.clone(),
                Some(_) => return Err(std::io::Error::other("The selected plugins directory is unavailable.").into()),
                None => tauri_app.path().resource_dir()?.join("plugins"),
            };
            #[cfg(target_os = "linux")]
            let is_demo = options.demo.is_some();
            #[allow(unused_mut)] // Provider injection is Linux-only.
            let mut app=tauri::async_runtime::block_on(async{
                match &options.demo{Some(root)=>App::demo(root).await,None=>App::desktop(plugins).await}
            }).map_err(|_|std::io::Error::other("Could not open Contact Hub. Check the data directory, running instance, plugin installation and secret service."))?;
            #[cfg(target_os = "linux")]
            if !is_demo {
                let provider = Arc::new(save_dialog::PortalSaveDialog::with_locale(app.dialog_locale()));
                app.set_save_dialog(provider.clone());
                app.set_open_file_dialog(provider.clone());
                app.set_folder_dialog(provider);
            }
            let mut rx=app.subscribe_renderer();
            let stop=app.shutdown_signal();
            let handle=tauri_app.handle().clone();
            tauri::async_runtime::spawn(async move{
                loop{
                    let next=tokio::select!{_=stop.cancelled()=>break, result=rx.recv()=>result};
                    let mut event=match next{Ok(e)=>e,Err(RecvError::Lagged(_))=>Invalidation::Reset,Err(RecvError::Closed)=>break};
                    event.redact_stale_activity_actor();
                    let _=handle.emit("core-change",event);
                }
            });
            tauri_app.manage(RendererLifetime {
                caller: app.shutdown_signal(),
                import: Mutex::new(FileImportOrigin::default()),
            });
            let app=Arc::new(app);
            tauri_app.manage(app.clone());
            #[cfg(target_os = "linux")]
            let start_hidden = {
                let start_hidden = !options.start_minimized && app.tray_preferences().start_hidden;
                match tray::install(tauri_app, &app, options.close_to_tray, start_hidden) {
                    Ok(()) => start_hidden,
                    Err(_) => {
                        if options.close_to_tray || start_hidden {
                            eprintln!("Contact Hub could not create a tray icon.");
                        }
                        false
                    }
                }
            };
            #[cfg(target_os = "linux")]
            if !is_demo {notifications::start(tauri_app.handle().clone(),app);}
            if let Some(window) = tauri_app.get_webview_window("main") {
                #[cfg(target_os = "linux")]
                {
                    let handle = tauri_app.handle().clone();
                    window_shortcuts::install(&window.gtk_window()?, move || handle.exit(0));
                    window_clipboard::install(&window)?;
                    if !start_hidden {
                        window.show()?;
                    }
                }
                if options.start_minimized {
                    let _ = window.minimize();
                }
            }
            Ok(())
        })
        .build(context);
    let app = match app {
        Ok(app) => app,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    app.run(|handle, event| {
        match event {
            RunEvent::WindowEvent { label, event: tauri::WindowEvent::Destroyed, .. } if label == "main" => {
                if let Some(renderer) = handle.try_state::<RendererLifetime>() {
                    renderer.import.lock().unwrap_or_else(PoisonError::into_inner).close();
                    renderer.caller.cancel();
                }
            }
            RunEvent::Exit => {
                if let Some(app) = handle.try_state::<Arc<App>>() {
                    tauri::async_runtime::block_on(app.shutdown());
                }
            }
            _ => {}
        }
    });
}
