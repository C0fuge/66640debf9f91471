use std::cell::Cell;

use gtk::{AccelFlags, AccelGroup, ApplicationWindow, gdk, prelude::*};

pub(crate) fn install(window: &ApplicationWindow, quit: impl FnOnce() + 'static) {
    let shortcuts = AccelGroup::new();
    let control = gdk::ModifierType::CONTROL_MASK;
    shortcuts.connect_accel_group(
        *gdk::keys::constants::m,
        control,
        AccelFlags::empty(),
        |_, target, _, _| {
            let Some(window) = target.downcast_ref::<ApplicationWindow>() else {
                return false;
            };
            window.iconify();
            true
        },
    );
    // Keep consuming repeated shortcut events while Tauri processes the exit.
    let quit = Cell::new(Some(quit));
    shortcuts.connect_accel_group(
        *gdk::keys::constants::q,
        control,
        AccelFlags::empty(),
        move |_, _, _, _| {
            if let Some(quit) = quit.take() {
                quit();
            }
            true
        },
    );
    window.add_accel_group(&shortcuts);
}
