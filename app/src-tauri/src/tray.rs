use ch_app::{App, Invalidation};
use gtk::prelude::{GtkWindowExt, WidgetExt};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tauri::{
    AppHandle, Manager, Window, WindowEvent,
    image::Image,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
};
use tokio::{sync::broadcast::error::RecvError, time::Instant};
use zbus::{Connection, Proxy, fdo::DBusProxy, names::BusName, proxy::CacheProperties};

const TRAY: &str = "contact-hub";
const SHOW: &str = "contact-hub-tray-show";
const QUIT: &str = "contact-hub-tray-quit";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const BUS_TIMEOUT: Duration = Duration::from_secs(1);

struct Lifecycle {
    registered: AtomicBool,
    hidden: AtomicBool,
    startup_pending: AtomicBool,
    force_close_to_tray: bool,
}

pub(crate) fn install(
    app: &tauri::App,
    core: &Arc<App>,
    force_close_to_tray: bool,
    start_hidden: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let icon = app
        .default_window_icon()
        .cloned()
        .map(Image::to_owned)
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
    let tray = TrayIconBuilder::with_id(TRAY)
        .icon(icon.clone())
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            SHOW => show_window(app, true),
            QUIT => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                activate_window(tray.app_handle());
            }
        })
        .build(app)?;
    app.manage(Lifecycle {
        registered: AtomicBool::new(false),
        hidden: AtomicBool::new(false),
        startup_pending: AtomicBool::new(start_hidden),
        force_close_to_tray,
    });

    let stop = core.shutdown_signal();
    let core = core.clone();
    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        tokio::select! {
            _ = stop.cancelled() => {},
            _ = watch_registration(&handle, start_hidden) => {},
            _ = watch_badge(&handle, &core, tray, icon) => {},
        }
    });
    Ok(())
}

pub(crate) fn window_event(window: &Window, event: &WindowEvent) {
    if let WindowEvent::CloseRequested { api, .. } = event
        && window.label() == "main"
        && let Some(lifecycle) = window.try_state::<Lifecycle>()
        && (lifecycle.force_close_to_tray
            || window.state::<Arc<App>>().tray_preferences().close_to_tray)
        && hide_window(window, &lifecycle)
    {
        api.prevent_close();
    }
}

fn hide_window(window: &Window, lifecycle: &Lifecycle) -> bool {
    let Ok(window) = window.gtk_window() else {
        return false;
    };
    hide_gtk_window(&window, lifecycle)
}

fn hide_gtk_window(window: &gtk::ApplicationWindow, lifecycle: &Lifecycle) -> bool {
    if !lifecycle.registered.load(Ordering::Acquire) {
        return false;
    }
    window.hide();
    lifecycle.hidden.store(true, Ordering::Release);
    true
}

fn activate_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main")
        && let Ok(window) = window.gtk_window()
        && window.is_visible()
        && window.is_active()
        && let Some(lifecycle) = app.try_state::<Lifecycle>()
        && hide_gtk_window(&window, &lifecycle)
    {
        return;
    }
    show_window(app, true);
}

#[tauri::command]
pub(crate) fn escape_to_tray(window: Window) {
    if window.label() != "main" {
        return;
    }
    let handle = window.clone();
    let _ = window.run_on_main_thread(move || {
        if !handle.state::<Arc<App>>().tray_preferences().escape_to_tray {
            return;
        }
        let hidden = handle
            .try_state::<Lifecycle>()
            .is_some_and(|lifecycle| hide_window(&handle, &lifecycle));
        if !hidden {
            let _ = handle.minimize();
        }
    });
}

pub(crate) fn show_window(app: &AppHandle, present: bool) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let Ok(window) = window.gtk_window() else {
        return;
    };
    // These callbacks run on the main thread. Show the WebView's GTK children
    // before presenting so a launch-hidden window also receives focus.
    window.show_all();
    if present {
        window.present();
    }
    if let Some(lifecycle) = app.try_state::<Lifecycle>() {
        lifecycle.startup_pending.store(false, Ordering::Release);
        lifecycle.hidden.store(false, Ordering::Release);
    }
}

async fn watch_registration(app: &AppHandle, start_hidden: bool) {
    let Ok(Ok(connection)) = tokio::time::timeout(BUS_TIMEOUT, Connection::session()).await else {
        update_registration(app, false);
        return;
    };
    if start_hidden {
        // The tray service may still be registering when setup returns. Wait
        // briefly for our own item, then reveal if it never appears.
        let registered = tokio::time::timeout(BUS_TIMEOUT, async {
            loop {
                match own_item_registered(&connection).await {
                    Ok(true) => break true,
                    Ok(false) => tokio::time::sleep(Duration::from_millis(100)).await,
                    Err(_) => break false,
                }
            }
        })
        .await
        .unwrap_or(false);
        if !update_registration(app, registered) {
            return;
        }
    }
    let mut ticks = tokio::time::interval(Duration::from_secs(2));
    loop {
        ticks.tick().await;
        let registered = matches!(
            tokio::time::timeout(BUS_TIMEOUT, own_item_registered(&connection)).await,
            Ok(Ok(true))
        );
        if !update_registration(app, registered) {
            return;
        }
    }
}

fn update_registration(app: &AppHandle, registered: bool) -> bool {
    let handle = app.clone();
    // Serialize the state transition and reveal with native close events.
    app.run_on_main_thread(move || {
        if let Some(lifecycle) = handle.try_state::<Lifecycle>() {
            lifecycle.registered.store(registered, Ordering::Release);
            if lifecycle.startup_pending.swap(false, Ordering::AcqRel) {
                lifecycle.hidden.store(true, Ordering::Release);
            }
            if !registered && lifecycle.hidden.load(Ordering::Acquire) {
                show_window(&handle, false);
            }
        }
    })
    .is_ok()
}

async fn watch_badge(handle: &AppHandle, core: &App, tray: TrayIcon, icon: Image<'static>) {
    let mut events = core.subscribe();
    let mut ticks = tokio::time::interval(Duration::from_secs(2));
    let mut dirty = true;
    let mut displayed = 0;
    let mut expires = None;
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(Invalidation::Account { .. } | Invalidation::Reset | Invalidation::Preferences
                    | Invalidation::ChatNotificationModeChanged { .. } | Invalidation::StorageUnavailable)
                    | Err(RecvError::Lagged(_)) => dirty = true,
                Ok(_) => {}
                Err(RecvError::Closed) => return,
            },
            _ = ticks.tick() => {
                if !handle.state::<Lifecycle>().registered.load(Ordering::Acquire) {
                    continue;
                }
                if !dirty && expires.is_none_or(|deadline| Instant::now() < deadline) {
                    continue;
                }
                let (count, next_expiry) = core.tray_unread().await;
                expires = next_expiry.and_then(|remaining| Instant::now().checked_add(remaining));
                dirty = count != displayed && !set_badge(&tray, &icon, count);
                if !dirty {
                    displayed = count;
                }
            }
        }
    }
}

fn set_badge(tray: &TrayIcon, icon: &Image<'static>, count: u64) -> bool {
    let image = if count == 0 {
        icon.clone()
    } else {
        let Some(image) = super::tray_badge::render(icon, count) else {
            return false;
        };
        image
    };
    tray.set_icon(Some(image)).is_ok()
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
