use std::{
    cell::{Cell, RefCell},
    ffi::CStr,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use ch_app::{NativePasteActivation, NativePasteContext, NativePastePoint};
use gtk::{Clipboard, SelectionData, gdk, gio, glib, prelude::*};
use tauri::WebviewWindow;
use tokio_util::sync::CancellationToken;
use webkit2gtk::{
    ContextMenu, ContextMenuAction, ContextMenuExt, ContextMenuItem, ContextMenuItemExt,
    HitTestResult, HitTestResultExt, WebView, WebViewExt,
};

use crate::native_file_drop::{available, emit_notices, trusted_app};

const URI_LIST: &str = "text/uri-list";
const GNOME_FILES: &str = "x-special/gnome-copied-files";
const MAX_FILES: usize = 10;
const MAX_TARGET_BYTES: i32 = 4096;
const MAX_PAYLOAD_BYTES: i32 = 128 * 1024;

#[derive(Default)]
struct ClipboardGeneration {
    life: CancellationToken,
    format: Cell<Option<&'static str>>,
    reading: Cell<bool>,
}

struct PendingRead(Rc<ClipboardGeneration>);
impl Drop for PendingRead {
    fn drop(&mut self) {
        self.0.reading.set(false);
    }
}

struct ClipboardOffer {
    generation: Rc<ClipboardGeneration>,
    format: &'static str,
    composer: NativePasteContext,
}

#[derive(Clone)]
struct ClipboardPaste {
    clipboard: Clipboard,
    generation: Rc<RefCell<Rc<ClipboardGeneration>>>,
    window: WebviewWindow,
}
impl ClipboardPaste {
    fn offer(&self, point: Option<NativePastePoint>) -> Option<ClipboardOffer> {
        let generation = self.generation.borrow().clone();
        let format = generation.format.get()?;
        let app = trusted_app(&self.window).filter(|_| available(&self.window))?;
        if generation.reading.get() {
            return None;
        }
        let composer = app.native_file_paste_context(generation.life.clone(), point)?;
        Some(ClipboardOffer {
            generation,
            format,
            composer,
        })
    }

    fn start(&self, offer: ClipboardOffer) -> bool {
        let Some(activation) = trusted_app(&self.window)
            .filter(|_| available(&self.window))
            .and_then(|app| app.activate_native_file_paste(offer.composer))
        else {
            return false;
        };
        if offer.generation.reading.replace(true) {
            return false;
        }
        let window = self.window.clone();
        request_files(
            &self.clipboard,
            offer.format,
            activation,
            PendingRead(offer.generation),
            move |activation, paths| {
                if available(&window)
                    && let Some(app) = trusted_app(&window)
                {
                    emit_notices(&window, app.capture_native_file_paste(activation, &paths));
                }
            },
        );
        true
    }
}

fn clipboard_format(targets: &SelectionData) -> Option<&'static str> {
    if !(1..=MAX_TARGET_BYTES).contains(&targets.length()) || targets.targets_include_image(false) {
        return None;
    }
    choose_file_format(targets.targets()?.into_iter().map(gdk::Atom::name))
}

fn choose_file_format(targets: impl IntoIterator<Item = impl AsRef<str>>) -> Option<&'static str> {
    let mut format = None;
    for target in targets {
        match target.as_ref() {
            name if name.starts_with("image/") => return None,
            "text/html" | "text/rtf" | "application/rtf" => return None,
            URI_LIST => format = Some(URI_LIST),
            GNOME_FILES => {
                format.get_or_insert(GNOME_FILES);
            }
            _ => {}
        }
    }
    format
}

fn observe_clipboard(clipboard: &Clipboard, current: &RefCell<Rc<ClipboardGeneration>>) {
    let observed = Rc::new(ClipboardGeneration::default());
    current.replace(observed.clone()).life.cancel();
    // Targets reveal available formats. File contents require an admitted native action.
    clipboard.request_contents(&gdk::Atom::intern("TARGETS"), move |_, targets| {
        let format = clipboard_format(targets);
        glib::idle_add_local_once(move || {
            if !observed.life.is_cancelled() {
                observed.format.set(format);
            }
        });
    });
}

#[derive(Default)]
struct MenuFocus {
    open: Cell<bool>,
    grabbed: Cell<bool>,
    selected: Cell<bool>,
}

fn stock_label(item: &ContextMenuItem) -> Option<&str> {
    // GTK3 WebKit releases before 2.52 expose the localized stock label through GtkAction.
    // SAFETY: the live menu item owns the returned action, which owns the borrowed label.
    unsafe {
        let action = webkit2gtk::ffi::webkit_context_menu_item_get_action(item.as_ptr());
        if action.is_null() {
            return None;
        }
        let label = gtk::ffi::gtk_action_get_label(action);
        if label.is_null() {
            None
        } else {
            CStr::from_ptr(label).to_str().ok()
        }
    }
}

fn menu_point(event: &gdk::Event, zoom: f64) -> Option<Option<NativePastePoint>> {
    if event.is_send_event() {
        return None;
    }
    if let Some(button) = event.downcast_ref::<gdk::EventButton>() {
        let (x, y) = button.position();
        return Some(Some(NativePastePoint {
            x: x / zoom,
            y: y / zoom,
        }));
    }
    let key = event.downcast_ref::<gdk::EventKey>()?;
    (key.keyval() == gdk::keys::constants::Menu
        || key.keyval() == gdk::keys::constants::F10
            && key.state().contains(gdk::ModifierType::SHIFT_MASK))
    .then_some(None)
}

fn wait_for_menu_focus(
    webview: glib::WeakRef<WebView>,
    paste: ClipboardPaste,
    offer: ClipboardOffer,
) {
    // GtkMenu dismisses and activates its action before the original WebView receives focus again.
    let mut offer = Some(offer);
    let deadline = Instant::now() + Duration::from_millis(300);
    glib::timeout_add_local(Duration::from_millis(10), move || {
        let Some(webview) = webview.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if Instant::now() >= deadline || !offer.as_ref().is_some_and(|offer| offer.composer.live())
        {
            return glib::ControlFlow::Break;
        }
        if !webview.has_focus() {
            return glib::ControlFlow::Continue;
        }
        if let Some(offer) = offer.take() {
            paste.start(offer);
        }
        glib::ControlFlow::Break
    });
}

fn setup_paste_menu(webview: &WebView, paste: ClipboardPaste, focus: Rc<MenuFocus>) {
    webview.connect_context_menu_dismissed({
        let focus = focus.clone();
        move |_| focus.open.set(false)
    });
    // Some WebKit context-menu invocations carry no GDK event. Keep those stock menus.
    webview.connect_local("context-menu", false, move |values| {
        let setup = || {
            let webview = values[0].get::<WebView>().ok()?;
            let menu = values[1].get::<ContextMenu>().ok()?;
            let event = values[2].get::<Option<gdk::Event>>().ok()??;
            let hit = values[3].get::<HitTestResult>().ok()?;
            if !webview.has_focus() || !hit.context_is_editable() {
                return None;
            }
            let point = menu_point(&event, webview.zoom_level())?;
            let (index, stock) = menu
                .items()
                .into_iter()
                .enumerate()
                .find(|(_, item)| item.stock_action() == ContextMenuAction::Paste)?;
            let index = i32::try_from(index).ok()?;
            let label = stock_label(&stock)?;
            let offer = Cell::new(Some(paste.offer(point)?));
            let action = gio::SimpleAction::new("contact-hub-paste-files", None);
            let webview = webview.downgrade();
            let paste = paste.clone();
            let focus = focus.clone();
            action.connect_activate({
                let focus = focus.clone();
                move |_, _| {
                    if let Some(offer) = offer.take() {
                        focus.selected.set(true);
                        wait_for_menu_focus(webview.clone(), paste.clone(), offer);
                    }
                }
            });
            let replacement = ContextMenuItem::from_gaction(&action, label, None);
            focus.open.set(true);
            focus.selected.set(false);
            menu.remove(&stock);
            menu.insert(&replacement, index);
            Some(())
        };
        let _ = setup();
        // Let WebKit display the original menu, with the single stock item replaced where eligible.
        Some(false.to_value())
    });
}

fn local_paths(format: &str, data: &[u8]) -> Option<Vec<PathBuf>> {
    if data.len() > MAX_PAYLOAD_BYTES as usize {
        return None;
    }
    let mut lines = std::str::from_utf8(data.strip_suffix(b"\0").unwrap_or(data))
        .ok()?
        .lines();
    if format == GNOME_FILES && !matches!(lines.next(), Some("copy" | "cut")) {
        return None;
    }
    let mut paths = Vec::new();
    for line in
        lines.filter(|line| !line.is_empty() && !(format == URI_LIST && line.starts_with('#')))
    {
        if paths.len() == MAX_FILES
            || !(line.starts_with("file:///") || line.starts_with("file://localhost/"))
            || line
                .bytes()
                .any(|byte| byte.is_ascii_control() || matches!(byte, b' ' | b'?' | b'#' | b'\\'))
        {
            return None;
        }
        let (path, _) = glib::filename_from_uri(line).ok()?;
        let bytes = path.as_os_str().as_encoded_bytes();
        if !path.is_absolute()
            || bytes.starts_with(b"//")
            || bytes.len() > 4096
            || bytes.iter().any(u8::is_ascii_control)
            || path.file_name().is_none()
            || bytes
                .split(|byte| *byte == b'/')
                .any(|part| matches!(part, b"." | b".."))
        {
            return None;
        }
        paths.push(path);
    }
    (!paths.is_empty()).then_some(paths)
}

fn request_files(
    clipboard: &Clipboard,
    format: &'static str,
    activation: NativePasteActivation,
    pending: PendingRead,
    complete: impl FnOnce(NativePasteActivation, Vec<PathBuf>) + 'static,
) {
    let atom = gdk::Atom::intern(format);
    clipboard.request_contents(&atom, move |_, selection| {
        let _pending = pending;
        if !activation.live()
            || selection.data_type() != atom
            || selection.format() != 8
            || !(1..=MAX_PAYLOAD_BYTES).contains(&selection.length())
        {
            return;
        }
        if let Some(paths) = local_paths(format, &selection.data()) {
            // Let queued GTK owner-change and focus events invalidate this read first.
            glib::idle_add_local_once(move || complete(activation, paths));
        }
    });
}

pub(crate) fn install(window: &WebviewWindow) -> tauri::Result<()> {
    let main = window.clone();
    window.with_webview(move |platform| {
        let Ok(window) = main.gtk_window() else {
            return;
        };
        let display = window.display();
        let Some(keymap) = gdk::Keymap::for_display(&display) else {
            return;
        };
        let clipboard = Clipboard::for_display(&display, &gdk::SELECTION_CLIPBOARD);
        let generation = Rc::new(RefCell::new(Rc::new(ClipboardGeneration::default())));
        let menu = Rc::new(MenuFocus::default());
        let owner_changed = clipboard.connect_local("owner-change", false, {
            let generation = generation.clone();
            move |values| {
                if let Ok(clipboard) = values[0].get::<Clipboard>() {
                    observe_clipboard(&clipboard, &generation);
                }
                None
            }
        });
        let held = Rc::new(Cell::new(None));
        window.connect_focus_out_event({
            let held = held.clone();
            let clipboard = clipboard.clone();
            let generation = generation.clone();
            let menu = menu.clone();
            move |_, _| {
                held.set(None);
                let menu_grab = menu.open.get()
                    && gtk::grab_get_current().is_some_and(|widget| widget.is::<gtk::Menu>());
                menu.grabbed.set(menu_grab);
                if !menu_grab {
                    observe_clipboard(&clipboard, &generation);
                }
                glib::Propagation::Proceed
            }
        });
        window.connect_focus_in_event({
            let clipboard = clipboard.clone();
            let generation = generation.clone();
            let menu = menu.clone();
            move |_, _| {
                if !menu.grabbed.replace(false) || !menu.selected.get() {
                    observe_clipboard(&clipboard, &generation);
                }
                glib::Propagation::Proceed
            }
        });
        window.connect_key_release_event({
            let held = held.clone();
            move |_, event| {
                if held.get() == Some(event.hardware_keycode()) {
                    held.set(None);
                }
                glib::Propagation::Proceed
            }
        });
        window.connect_destroy({
            let clipboard = clipboard.clone();
            let generation = generation.clone();
            let owner_changed = Cell::new(Some(owner_changed));
            move |_| {
                generation.borrow().life.cancel();
                if let Some(handler) = owner_changed.take() {
                    clipboard.disconnect(handler);
                }
            }
        });
        observe_clipboard(&clipboard, &generation);
        let paste = ClipboardPaste {
            clipboard,
            generation,
            window: main,
        };
        let webview = platform.inner();
        setup_paste_menu(&webview, paste.clone(), menu);
        let webview = webview.downgrade();
        window.connect_key_press_event(move |_, event| {
            let mut modifiers = event.state();
            keymap.add_virtual_modifiers(&mut modifiers);
            if event.is_send_event()
                || event.keyval().to_lower() != gdk::keys::constants::v
                || modifiers & gtk::accelerator_get_default_mod_mask()
                    != gdk::ModifierType::CONTROL_MASK
                || !webview.upgrade().is_some_and(|view| view.has_focus())
            {
                return glib::Propagation::Proceed;
            }
            let key = event.hardware_keycode();
            if held.get() == Some(key) {
                return glib::Propagation::Stop;
            }
            if !paste.offer(None).is_some_and(|offer| paste.start(offer)) {
                return glib::Propagation::Proceed;
            }
            held.set(Some(key));
            // The same press must not paste a file manager's plain-text export into the draft.
            glib::Propagation::Stop
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_file_formats_take_precedence_over_plain_path_exports() {
        let plain = ["text/plain", "UTF8_STRING"];
        assert_eq!(choose_file_format(plain), None);
        assert_eq!(
            choose_file_format([GNOME_FILES, plain[0], plain[1]]),
            Some(GNOME_FILES)
        );
        assert_eq!(
            choose_file_format([plain[1], GNOME_FILES, URI_LIST]),
            Some(URI_LIST)
        );
        assert_eq!(
            choose_file_format([URI_LIST, GNOME_FILES, plain[1]]),
            Some(URI_LIST)
        );
        assert_eq!(choose_file_format([URI_LIST, "image/png", plain[1]]), None);
        assert_eq!(
            choose_file_format(["text/html", GNOME_FILES, plain[1]]),
            None
        );
    }

    #[test]
    fn file_manager_formats_preserve_order_and_decode_ordinary_local_paths() {
        let expected = vec![
            PathBuf::from("/tmp/first report.txt"),
            PathBuf::from("/tmp/#second.png"),
        ];
        let uris = "file:///tmp/first%20report.txt\r\nfile:///tmp/%23second.png\r\n";
        assert_eq!(
            local_paths(URI_LIST, format!("# files\r\n{uris}").as_bytes()),
            Some(expected.clone())
        );
        assert_eq!(
            local_paths(GNOME_FILES, format!("cut\r\n{uris}\0").as_bytes()),
            Some(expected)
        );
    }

    #[test]
    fn remote_malformed_unbounded_or_ambiguous_offers_are_rejected_as_batches() {
        for invalid in [
            "https://example.test/a",
            "file://remote/tmp/a",
            "file:////remote/a",
            "file:///tmp/%00a",
            "file:///tmp/a?query",
            "file:///tmp/%2e%2e/a",
            "file:///tmp/a#anchor",
            "file:///tmp/bad%zz",
        ] {
            let offer = format!("file:///tmp/known\n{invalid}\n");
            assert_eq!(local_paths(URI_LIST, offer.as_bytes()), None, "{invalid}");
        }
        assert_eq!(
            local_paths(URI_LIST, "file:///tmp/a\n".repeat(MAX_FILES + 1).as_bytes()),
            None
        );
        assert_eq!(local_paths(GNOME_FILES, b"file:///tmp/no-action"), None);
    }
}
