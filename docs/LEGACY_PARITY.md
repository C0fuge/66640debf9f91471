# Legacy Contact Hub parity

The comparison uses the features reachable in the old PySide Contact Hub.
Telegram and MAX still have separate chats for each account. Local relationship
tags belong to the person linked to those chats.

## Desktop workflows in the current batch

| Workflow | Acceptance check |
|---|---|
| Relationship categories | Create, rename, reorder and remove a category. Assign it to an original cached contact, filter chats, and apply per-category notification rules and quiet hours. A changed contact link must require a fresh selection. |
| Search | Search saved messages across accounts with Ctrl+K or use Ctrl+F in the selected conversation. Open the exact hit in its original chat and topic. |
| MAX earlier history | Scroll or click to load an earlier page into the thread. Keep local history accessible, retain unproven gaps, and expose the limit of timestamp-only server results. |
| Drafts | Retain text and formatting by account, chat and topic across app restart. Keep both versions on a conflict. Use the connected Telegram draft operation when its original account and target remain current. |
| Streamer mode | Toggle body and preview masking in settings or with Ctrl+Shift+S. Confirm that settings Cancel and restart restore the committed setting and that masked previews leave the DOM. |
| Edit history | Open the saved earlier texts from the edited marker, including more than one page and an offline account. Require the exact message in the original conversation. |
| Polls | Offer public voting, multiple answers and a quiz where the plugin declares the corresponding option. Reject a contradictory platform acknowledgement and keep ordinary creation compatible. |
| Offline import | Preserve distinct legacy account slots, folders, drafts, saved message metadata and activity from an archive. Confirm that import leaves the source SQLite and WAL files byte-identical and that every imported account is disabled. |
| Unread and scroll position | Open the conversation at the first unread cached incoming message. Mark an incomplete interval explicitly when the visible page runs out. Show the top message's date while scrolling, and hide it when idle. |
| Unread mentions and reactions | In a supported Telegram chat or topic, open the exact unread targets in the order returned by the connector. A completed review clears the applicable badge after a matching platform acknowledgement. Ghost mode and incomplete lists allow navigation without clearing the badge. |
| Telegram albums | Group adjacent observed photo/video messages and preserve actions and cached navigation for each member. Send staged photo and MP4 files immediately as one ordered group with a single caption. Adopt the returned group atomically, and leave the stages reusable when local validation fails before dispatch. |
| Cached gallery | Move between the observed photo/video attachments in the same contiguous topic interval. Require the exact attachment owner and close the previous file before opening another. |
| Download from the media viewer | Choose **Download and open** for an uncached photo, video, voice note or song. Follow progress from its exact job, then open the same attachment after a confirmed completion if its original viewer and conversation are still current. |
| Saved photo controls | Fit, zoom, pan and rotate a decoded photo with pointer controls or the original shortcuts. Reset the transform when opening another attachment. |
| Saved gallery full screen | Open the current saved photo or video in the browser's full-screen mode. Leave with Escape and keep the same viewer and file. Navigate cached attachments with arrow or page keys, and use M, J/L or Space on the current video. |
| Saved gallery actions | Focus the open attachment's original message, save a copy of the exact selected attachment, or open the original message's forward or delete confirmation after the viewer's close is acknowledged. |
| Cached audio playlist | Start a saved voice note or song explicitly. Advance to the next observed track of the same kind after playback ends, or use the track buttons. Keep playback inside the current unchanged topic and stop when the next attachment is unavailable. |
| Chat-list activity | Show separately cached unread message, mention and reaction counts. Display the saved chat draft or the sender of the exact latest cached group message in the inbox, archive, category views and account folders. Hide draft text and sender labels in streamer mode. |
| Chat-list thumbnails | Preview the exact latest cached photo, video, GIF, video note or sticker ahead of its caption. Exercise the same thumbnail in the inbox, archive, categories and account folders. Hide media spoilers and omit thumbnails in streamer mode. |
| Shared local folders | Create, rename, reorder and remove local folders. Save a batch of edits or cancel it. Add a saved Telegram or MAX chat from its own chat menu, then open it in its original account from the shared tab. Archived members appear alongside the other saved members. |
| Inbound composing indicators | Show received composing actions in the correct account and chat for at most six seconds from receipt. A Telegram group row names its latest composing member when the same account has that name saved. The open thread shows only its exact topic. Telegram can cancel an individual person's indicator. MAX uses its original chat-level typing event. Streamer mode uses generic labels. The view sends no status updates. |
| Composer send keys | Keep Enter as the default send key. Save the Ctrl+Enter-only mode and verify plain Enter inserts a line break until the setting is changed again. |
| Composer suggestions | Complete Unicode emoji from legacy shortcodes. Complete public usernames from the exact selected group when its connector supports mentions. Telegram can also link a member without a public username by their original user ID. Open the linked user’s profile from the saved timeline message. Preserve draft formatting and only suggest public handles in streamer mode. |
| Composer file input | Paste an image, or use Ctrl+V or **Paste** in the focused Linux editor's context menu to prepare local files copied by a file manager as `text/uri-list` or `x-special/gnome-copied-files`. Drag files over the editor or message history. Prepare files in order in the original conversation and wait for an explicit send. Stop pending files on conversation change and allow review of any files already prepared. |
| Voice recording | Record with the microphone, stop and listen, then explicitly send a native voice message in the original Telegram or MAX chat. Preserve the selected reply, stop recording when the chat or connection changes, and keep an unconfirmed send visible in the original chat after remount. |
| Round-video recording | Record square camera footage with microphone audio in the desktop recording view, watch the round preview, and explicitly send a native video note in the original Telegram or MAX chat. Cap the video at one minute. Require the local AVC/AAC recorder and free all tracks after stop, cancel or a scope change. |
| Send text silently | Send one text message or reply without sound when the current connector advertises support. Keep the one-shot setting in the admitted outbox item and retain the draft if admission cannot be confirmed. |
| Scheduled text and replies | Choose a local date and time for a text message or reply in Telegram or MAX. Show the pending item separately from chat history. Mark it scheduled only when the original connector returns an ID for the exact submitted time. Telegram's queue shows the remote entries. |
| Forward to several chats | Select up to 16 messages and 16 reviewed chats from the source account. Deliver messages in their selection order and report how many reached each chat. Stop at the first refusal or unconfirmed send. Telegram offers the original option to hide the sender’s name. |
| Keyboard chat navigation | Move within the visible chat list with Ctrl+Tab, Ctrl+Page Up/Down, or the focused row's arrow keys. Use Alt+Up/Down for unread chats, Ctrl+digits for folder tabs, and Ctrl+W to close the selected chat. Open settings with Ctrl+, and toggle ghost mode with Ctrl+Shift+G. |
| Explicit read receipt | Mark the latest displayed incoming message read with the original history selection. In ghost mode apply the choice locally. With MAX, preserve unread counters until the matching staged zero and final acknowledgement settle. |
| Automatic read receipts | Enable the Privacy preference and open a chat or topic with its latest incoming target visible. The same receipt selection applies to an original live incoming message and when returning to the same visible conversation. Keep automatic receipts off until enabled and suspend them in ghost mode. |
| Channel comments | Open the comment strip below a Telegram post, including an empty discussion. Send formatted text to the exact reviewed group and root message. Show the resulting comment in the discussion panel after confirmation, keeping the channel history intact. |
| Service messages | Show typed Telegram and MAX events as separate timeline rows and use the exact latest saved event in chat previews. Open a verified pin target from its original thread. Import the legacy service details together with the original archived message. |
| Automatic media download | Set separate photo, video, file and audio limits for private chats, groups and channels. The defaults are off until configured. Use the original attachment size or a verified MAX HTTP length for photos, video, audio and selected album members. An explicit download can reuse verified bytes from a matching automatic transfer. |
| Persistent audio player | Keep a saved track playing in the app audio bar while opening a different chat or account. Pause, seek, choose another locally available track, return to its original message or close the player. The player releases revoked media when the original topic, chat or account becomes invalid. |
| Saved photo clipboard | Copy the open saved photo as an image and open a saved attachment's original folder from the Linux desktop viewer. Keep the viewer open and reject a closed attachment session. |
| Scheduled Telegram attachment | Explicitly review the time, caption and selected reply of one prepared photo, video or document. A correlated queue receipt confirms scheduling. The message first appears in ordinary History after Telegram delivers it. |
| Scheduled Telegram album | Review the order, caption, selected reply and local time of a prepared photo/video album. A confirmed receipt lists every original member in order. The scheduled members stay outside ordinary History until Telegram delivers them. |
| Scheduled Telegram queue | Edit the time of eligible formatted and link-preview text without losing its appearance. Replace text with a plain draft after explicit review. Send now or delete an eligible attachment, one ordinary photo or video album member, or an ordinary direct-chat entry already set to deliver when its recipient is online. Leave the content of those entries read-only. |
| Silent attachment sends | Choose to send an individual prepared file or an album without sound during attachment review. An album can use the current selected reply after explicit review. Ordinary sends retain their default delivery settings. |
| Telegram media captions | Add, edit or remove the caption of an outgoing photo, video, GIF, audio or document. Keep the original file, album membership and locally downloaded bytes. |
| Desktop notification policy | Apply global quiet hours and the optional exception for verified incoming mentions or replies. A separate silent category still suppresses sound when the mention bypasses another category's suppression. Toggle direct, group and channel notifications independently. An explicit per-chat opt-in still respects quiet hours. |
| Desktop notification actions | Mark the original chat or topic read without opening the window. An inline-capable desktop can send one plain reply in the original conversation and mark the original watermark read after confirmation. Other desktops open the original composer for Reply. |
| Desktop notification exceptions | Choose the general setting, always notify, or never notify in the original chat's options. Review and edit the same modes under Settings → Notifications → Exceptions. Choose a local sound for a chat or restore the default. Keep the platform mute and custom sound on mode changes. Reject a saved form for a replaced chat. In a desktop notification, Reply focuses the composer in the original chat and topic. |
| Per-chat wallpaper | Choose a light/dark preset or a static PNG, JPEG or WebP up to 2 MiB. Apply it to one chat and its topics, or return that chat to the global setting. Offline import carries forward the ten legacy presets. To use a picture again after import, choose its file explicitly. |
| Settings search | Find available settings by English or Russian labels and keywords. Jump to the original section or field with the mouse or keyboard while retaining pending edits. |
| Cache management | Under Data and storage, inspect indexed message thumbnails, downloads and avatars, clear a chosen category, and open an account cache folder. The total also measures matching files in the managed Telegram cache directory when the bounded scan completes. The optional download limit evicts the oldest files with verified bundled-download provenance. |
| Local activity history | Opt in under Privacy to record verified live sightings on this device. The direct-chat profile shows the ten latest entries, supports scoped Clear and can use a tracked last seen when the platform status is vague. Imported entries stay available when enabled. Limited or unattributed platform events are skipped. |
| Application passcode | Find the passcode under Settings → Privacy. Keep startup and explicit locking, with optional idle locking from one minute to five hours. New passcodes default to manual-only idle behavior. |
| Desktop window shortcuts | With the Linux window focused, minimize with Ctrl+M and quit with Ctrl+Q, including when close-to-tray is enabled. Closing the window still hides it when the tray is available. |
| Linux tray settings | Save close-to-tray, startup hidden, Escape-to-tray and unread badge preferences. Click the tray icon to restore the window or hide it when focused. Restore through the tray menu as well, and automatically reveal the window if the tray disappears. Count unread messages from the saved chat list with an option to include muted chats. |
| Save folder | Set a default folder with the Linux file chooser, or ask where to save each copy. Review the original attachment and keep existing destination files intact. If a saved folder moves or becomes unavailable, choose a destination again. |
| Desktop database backup | Save a standalone SQLite snapshot via the native chooser. Restore it to a new private profile directory with its accounts disabled. The database-only snapshot omits the app passcode verifier and leaves the running profile in place. |
| Desktop profile archive | Optionally include verified indexed cache files, bundled Telegram and MAX sessions, stored account credentials and the App Lock verifier. All options start off. The archive is unencrypted. Ordinary restore accepts archives without sign-in data. Restoring sessions, credentials or the verifier requires separate confirmation. Restores use a new private profile with disabled accounts and an isolated keyring namespace. An included verifier keeps the same passcode and clears previous retry penalties. |
| Desktop bundle | Install a verified Linux bundle into the user menu, update without replacing the active release before setup succeeds, opt into autostart, and uninstall while preserving application data. |

## Remaining legacy workflows

| Area | Work to verify or complete from the old UI |
|---|---|
| Composer and message actions | Paid, business, repeating and other unrecognized Telegram queue entries stay visible when available. They need a separately verified action before editing or sending through CH. |
| Transition | Rebinding archived conversations requires independent confirmation of the remote account and conversation identities. Live sends and notifications need dedicated test targets. |

Keep the old app and its sessions available during the transition. A passing
synthetic run verifies the build and its exercised workflows.
The legacy import command accepts the old SQLite database. It creates a separate
archive with disabled accounts. The new profile archive uses its own format.

## Verified Linux checkpoint

AppImage run `50823540085` verified both bundled connector environments and
started the desktop with a disposable offline profile. Its source matched
Verify `50817165758` for `6063433c`. An isolated package test restored indexed
MAX cache bytes, Telegram and MAX sessions, and synthetic credentials into a
new private profile using GNOME Secret Service. Both accounts remained disabled
after reopening. The test used a file chooser fixture. The native GTK chooser
and App Lock restore were exercised separately with Linux package `50805315530`.
The same Linux package passed primary tray activation, focus restoration,
watcher recovery and Quit in a private X11 session.

Run `49921740440` passed 837 UI tests and the Python, Rust and native WebKit
checks for source `d3821c6a`. In the isolated packaged X11 demo, opening an
unsaved image through Shared media and clicking Download and open once created
one job for the original message and displayed its complete 320×240 PNG.
The saved bytes matched the original fixture.

Run `49886231613` passed 823 UI tests and the Python, Rust and native WebKit
checks for source `68400e79`. It covers explicit download and opening of an
unsaved photo, video, voice recording or audio track from the viewer, with
original attachment and history checks after download in Chromium. A later
packaged X11 smoke in the isolated demo found that opening an uncached photo
through Shared media could reject the download before caching the image.
The newer packaged run above verified the repaired route.

Run `49880272645` passed 822 UI tests and the Python, Rust and native WebKit
checks for source `23134620`. It covers a single original review for selection
forwarding, Telegram’s hide-sender option, the notification Reply composer
handoff and native composer Paste with files. The corresponding Linux package
verified 162 manifest entries and both executables. In an isolated packaged
X11 run, native right-click Paste prepared the exact GNOME and URI-list file
clipboard bytes, preserved the visible draft and left the outbox empty.
A plain file URI pasted as ordinary draft text.

Run `49755197157` passed the UI, Python, Rust and native WebKit checks for
source `02a3c110`. It covers automatic read on mobile reopen, linked Telegram
mentions and their profile lookup, folder-rule and scheduling fixture fixes,
Linux keyboard shortcuts, file-manager clipboard preparation and per-chat
notification sounds. The Linux package verified 162 manifest entries and both
executables. In an isolated packaged run, Ctrl+M issued the X11 iconify request
and Ctrl+Q exited successfully. Both Linux clipboard file formats prepared
byte-identical attachments with the draft and outbox untouched. With a private
tray host, window close hid the same window that the tray menu restored, and
tray Quit exited successfully.

Run `48711665148` passed the UI, Python, Rust and native WebKit checks for
source `e3507787`. The run covers scheduled text, unread targets and automatic
read receipts, Telegram channel comments, imported service messages and
navigation to their saved pin targets. The Linux package verified 162 files
and both executable entrypoints. With an isolated desktop account, dropping
two files and pasting one image prepared attachments without adding an outbox
entry.

Run `48697777344` passed the UI, Python, Rust and native WebKit checks for
source `d1d598f9`, including recording and attachment preparation. The release
bundle verified all 156 files and both executable entrypoints. In the packaged
app, an image from the system clipboard became a ready attachment without
queuing a send.

Run `48678568874` passed the UI, Python, Rust and native WebKit checks for
source `92bf8108`, including the saved gallery controls and actions. The
gallery's full-screen transitions were also exercised directly on WebKitGTK.

An earlier isolated installation from run `48659465227` checked both plugin
manifest entrypoints, menu and autostart entries, and uninstall with data
preserved. The packaged CLI imported both synthetic accounts disabled and
preserved the original SQLite bytes. The desktop rendered its demo window in
an isolated X11 session.
