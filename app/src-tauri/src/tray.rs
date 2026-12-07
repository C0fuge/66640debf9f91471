use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tauri::{
    AppHandle, Manager, Window, WindowEvent,
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};
use zbus::{Connection, Proxy, fdo::DBusProxy, names::BusName, proxy::CacheProperties};

const SHOW: &str = "contact-hub-tray-show";
const QUIT: &str = "contact-hub-tray-quit";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const BUS_TIMEOUT: Duration = Duration::from_secs(1);

struct Lifecycle {
    registered: AtomicBool,
    hidden: AtomicBool,
    _icon_dir: tempfile::TempDir,
}

pub(crate) fn install(
    app: &tauri::App,
    core: &ch_app::App,
) -> Result<(), Box<dyn std::error::Error>> {
    // The pinned Linux tray library loads these same SONAMEs. Probe first so a
    // missing runtime library leaves the window usable instead of panicking.
    // SAFETY: fixed system library names, with no supplied paths or symbols.
    let _library = unsafe {
        libloading::Library::new("libayatana-appindicator3.so.1")
            .or_else(|_| libloading::Library::new("libappindicator3.so.1"))?
    };
    let icon_dir = tempfile::Builder::new()
        .prefix("contact-hub-tray-")
        .tempdir()?;
    let icon = app
        .default_window_icon()
        .cloned()
        .ok_or_else(|| io::Error::other("Missing Contact Hub icon"))?;
    let preferences = tauri::async_runtime::block_on(core.request(serde_json::json!({
        "method": "getAppPreferences", "params": {}
    })));
    let (show, quit) = if preferences["value"]["preferences"]["locale"] == "ru" {
        ("Показать Contact Hub", "Выйти")
    } else {
        ("Show Contact Hub", "Quit")
    };
    let show = MenuItem::with_id(app, SHOW, show, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, QUIT, quit, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    TrayIconBuilder::with_id("contact-hub")
        .icon(icon)
        .menu(&menu)
        .temp_dir_path(icon_dir.path())
        .on_menu_event(|app, event| match event.id().as_ref() {
            SHOW => show_window(app, true),
            QUIT => app.exit(0),
            _ => {}
        })
        .build(app)?;
    app.manage(Lifecycle {
        registered: AtomicBool::new(false),
        hidden: AtomicBool::new(false),
        _icon_dir: icon_dir,
    });

    let stop = core.shutdown_signal();
    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        tokio::select! {
            _ = stop.cancelled() => {},
            _ = watch_registration(&handle) => {},
        }
    });
    Ok(())
}

pub(crate) fn window_event(window: &Window, event: &WindowEvent) {
    if let WindowEvent::CloseRequested { api, .. } = event
        && window.label() == "main"
        && let Some(lifecycle) = window.try_state::<Lifecycle>()
        && lifecycle.registered.load(Ordering::Acquire)
        && window.hide().is_ok()
    {
        lifecycle.hidden.store(true, Ordering::Release);
        api.prevent_close();
    }
}

fn show_window(app: &AppHandle, focus: bool) {
    if let Some(window) = app.get_webview_window("main")
        && window.show().is_ok()
    {
        if let Some(lifecycle) = app.try_state::<Lifecycle>() {
            lifecycle.hidden.store(false, Ordering::Release);
        }
        let _ = window.unminimize();
        if focus {
            let _ = window.set_focus();
        }
    }
}

async fn watch_registration(app: &AppHandle) {
    let Ok(Ok(connection)) = tokio::time::timeout(BUS_TIMEOUT, Connection::session()).await else {
        return;
    };
    let mut ticks = tokio::time::interval(Duration::from_secs(2));
    loop {
        ticks.tick().await;
        let registered = matches!(
            tokio::time::timeout(BUS_TIMEOUT, own_item_registered(&connection)).await,
            Ok(Ok(true))
        );
        let handle = app.clone();
        // Serialize the state transition and reveal with native close events.
        if app
            .run_on_main_thread(move || {
                if let Some(lifecycle) = handle.try_state::<Lifecycle>() {
                    lifecycle.registered.store(registered, Ordering::Release);
                    if !registered && lifecycle.hidden.load(Ordering::Acquire) {
                        show_window(&handle, false);
                    }
                }
            })
            .is_err()
        {
            return;
        }
    }
}

async fn own_item_registered(connection: &Connection) -> zbus::Result<bool> {
    let watcher = zbus::proxy::Builder::<Proxy<'_>>::new(connection)
        .destination(WATCHER)?
        .path("/StatusNotifierWatcher")?
        .interface(WATCHER)?
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    if !watcher
        .get_property::<bool>("IsStatusNotifierHostRegistered")
        .await?
    {
        return Ok(false);
    }

    let items = watcher
        .get_property::<Vec<String>>("RegisteredStatusNotifierItems")
        .await?;
    let dbus = DBusProxy::new(connection).await?;
    for item in items.iter().take(128) {
        // Watchers report a bus name alone or a bus name followed by an object
        // path. Resolve the name with the bus to identify our only tray item.
        let service = item.split('/').next().unwrap_or_default();
        if let Ok(name) = BusName::try_from(service)
            && dbus.get_connection_unix_process_id(name).await.ok() == Some(std::process::id())
        {
            return Ok(true);
        }
    }
    Ok(false)
}
