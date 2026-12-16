# Desktop launch options

On Linux, App settings controls whether closing the window leaves Contact Hub
in the tray and whether it starts hidden. Contact Hub hides only once the desktop
panel has registered its icon. If the panel loses the icon while the window is
hidden, the window reappears. Closing the window exits normally without a tray.
The tray menu offers **Show Contact Hub** and **Quit**.

The optional Escape shortcut dismisses open views before hiding the window. It
minimizes to the taskbar when the tray is unavailable. The unread badge can
include muted chats and is independent of desktop notifications.

`contact-hub --start-minimized` explicitly starts minimized in the taskbar.
`contact-hub --close-to-tray` enables close-to-tray for that Linux session even
if it is disabled in App settings. Both switches can be combined with each
other and with `--demo <rebuild-root>`. Tray menu labels use the saved language
at launch.
