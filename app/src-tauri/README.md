# Desktop launch options

`contact-hub --start-minimized` starts Contact Hub minimized in the taskbar.

On Linux, `contact-hub --close-to-tray` uses the panel's Status Notifier area.
Closing the main window hides it while the panel has registered the Contact Hub
icon. **Show Contact Hub** reopens the window and **Quit** shuts down Contact Hub.
If the panel loses the icon while the window is hidden, the window reappears.
Closing the window exits normally when the tray is unavailable.

The options can be combined with each other and with `--demo <rebuild-root>`.
Tray labels use the saved Contact Hub language at launch.
