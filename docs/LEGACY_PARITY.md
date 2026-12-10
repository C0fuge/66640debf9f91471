# Legacy Contact Hub parity

The comparison uses the features reachable in the old PySide Contact Hub.
Telegram and MAX still have separate chats for each account. Local relationship
tags belong to the person linked to those chats.

## Desktop workflows in the current batch

| Workflow | Acceptance check |
|---|---|
| Relationship categories | Create, rename, reorder and remove a category. Assign it to an original cached contact, filter chats, and apply per-category notification rules and quiet hours. A changed contact link must require a fresh selection. |
| Search | Search saved messages across accounts with the existing search filters. Open the exact hit in its original chat and topic. |
| MAX earlier history | Scroll or click to load an earlier page into the thread. Keep local history accessible, retain unproven gaps, and expose the limit of timestamp-only server results. |
| Drafts | Retain text and formatting by account, chat and topic across app restart. Keep both versions on a conflict. Use the connected Telegram draft operation when its original account and target remain current. |
| Streamer mode | Toggle body and preview masking in settings or with Ctrl+Shift+S. Confirm that settings Cancel and restart restore the committed setting and that masked previews leave the DOM. |
| Edit history | Open the saved earlier texts from the edited marker, including more than one page and an offline account. Require the exact message in the original conversation. |
| Polls | Offer public voting, multiple answers and a quiz where the plugin declares the corresponding option. Reject a contradictory platform acknowledgement and keep ordinary creation compatible. |
| Offline import | Preserve distinct legacy account slots, folders, drafts, saved message metadata and activity from an archive. Confirm that import leaves the source SQLite and WAL files byte-identical and that every imported account is disabled. |

## Remaining legacy workflows

| Area | Work to verify or complete from the old UI |
|---|---|
| Timeline | First-unread opening, unread divider, floating date, mention and reaction jumps, direct channel comments and custom service-message rows. |
| Chat list and navigation | Last sender and media thumbnail, draft and typing indicators, mention and reaction badges, full keyboard navigation, and shared local folders. |
| Composer and message actions | Telegram album selection, clipboard and drag-and-drop file input, voice and round-video recording, scheduled and silent send controls, mention and emoji completion, multi-target forwarding, and media caption edits. |
| Media | Incoming Telegram album grouping, gallery navigation, continuous voice and music playback, and per-chat-kind download policies. |
| Desktop and privacy | Global quiet hours, mention overrides, per-chat notification exceptions and notification reply and mark-read actions. Review passcode, tray, activity history and cache controls against the old workflows. |
| Appearance and installation | Searchable settings, per-chat wallpaper, configurable shortcuts, desktop installation and update workflow. |
| Transition | Verify backups and an offline import from the owner's actual data. Confirm the remote identities before rebinding archived conversations. Test sign-in, sync, send and notifications on both actual accounts. |

Keep the old app and its sessions available during the transition. A passing
synthetic run verifies the build and its exercised workflows.
