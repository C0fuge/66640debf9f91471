# ADR 0035: named palettes and eight accent presets

Status: primary review accepted for isolated implementation, 2026-11-30.
Depends on complete preceding App49 verification; a full gate on exact combined
source may satisfy this dependency. Implements only the named-palette/accent
subset of REBUILD_PROMPT Themes. No DB migration or plugin/SDK schema change.

## Same operations and five preference fields

App operation count stays49. Reuse getAppPreferences({}) and
saveAppPreferences({expectedRevision,preferences}), returning
`{revision:canonicalU64DecimalString,preferences:AppPreferences}`. Preferences
still has exactly FIVE required fields: theme, accent, incomingBubble,
outgoingBubble, locale. RGB is exactly # plus six hex digits, normalized lowercase
on native wire; bubble fields alone allow null. Locale stays en|ru. No loose CSS,
URLs, paths, arbitrary token maps, preset index/name or system-following flag.

Theme has exactly14 allowed IDs:
`dark,light,day,day_blue,sakura,sunrise,lavender,night,night_green,midnight_violet,
deep_forest,ocean,rose_night,amoled`. The first TWO retain the EXACT existing
dark/light token maps; they are NOT aliases for Night/Day, whose colors differ.
Reading old preferences or opening settings must not silently change appearance.
Save with dark/light returns that same value, preserving existing consumers and
exact saved-response comparisons. A named choice requires explicit user input.

## Strict persisted version2, no automatic migration

Keep the same settings key `app.preferences.v1`. Stored versions both have exactly
seven fields: `{version,revision,theme,accent,incomingBubble,outgoingBubble,locale}`.
Revision is stored as u64 and returned as its canonical decimal string; never
route it through JS Number or reset it during an upgrade. Version1 accepts ONLY
the original dark|light enum. Version2 accepts the explicit14-ID enum above.

Retain the bounded SQL read: reject documents >=1024 UTF-8 bytes before loading
their content. Read a bounded version discriminator, then deserialize the
ORIGINAL JSON into a strict version-specific struct, rejecting duplicate fields,
unknown/extra/missing fields, null/wrong types and invalid enum/color/revision.
Do not deserialize via a Value that has already collapsed duplicate keys, or
accept version1 named IDs by accidentally using the expanded enum for both.

Version1 Get returns its existing five values and revision, with NO write/event.
Missing row still returns current defaults: revision0, dark, #9dd6c4, null/null,
en; no row is inserted. Only explicit successful Save writes version2. Under the
existing single transaction: strictly read version1/2, compare expected revision,
checked+1, replace ONLY this key, commit, then publish preferences/update native
locale. Saving compatibility dark/light also upgrades only on that explicit Save.
Retain actual one-save/four-read ownership, storage/stop checks and shutdown drain.

Unknown future version, unknown palette ID, corrupt or oversized document fails
Get AND Save while preserving raw bytes. Safe visible defaults never authorize
overwriting unreadable authoritative data. Older binaries keep their fail-closed
version2 behavior. Old requests using dark/light remain supported; old clients
that cannot validate named IDs fail safely rather than silently downgrade them.
CAS/conflict/lost response, explicit reread, latest-value Cancel and transport
authority-epoch rules from ADR0031 remain unchanged.

## Fixed palette inputs and complete static maps

Ground truth is the actual palette constants in legacy `gui/palettes.py:65-181`,
read as text only. Do not import legacy Python/backend or access its data. Copy
only the12 requested definitions, excluding Lagoon/Ember. Ignore the old module
header describing whole-palette colorizing; current user rules and tokens()
documentation require accent-only changes.

| Name / ID | Mode | Window/surface | Chat canvas | Incoming | Outgoing | Native accent |
|---|---|---|---|---|---|---|
| Day / day | light | #ffffff | #9bbe8f | #ffffff | #effdde | #40a7e3 |
| Day Blue / day_blue | light | #ffffff | #74b4e0 | #ffffff | #def1fd | #40a7e3 |
| Sakura / sakura | light | #fff8fb | #f3cddc | #ffffff | #ffe1ec | #e0457b |
| Sunrise / sunrise | light | #fffaf3 | #f2cf9f | #ffffff | #ffe8c7 | #e8830c |
| Lavender / lavender | light | #faf8ff | #cfc0ee | #ffffff | #e7ddff | #7b52dc |
| Night / night | dark | #17212b | #0e1621 | #182533 | #2b5278 | #5288c1 |
| Night Green / night_green | dark | #282e33 | #18191d | #33393f | #2a2f33 | #3fc1b0 |
| Midnight Violet / midnight_violet | dark | #1b1726 | #120f1c | #241e33 | #4b3a7d | #9b7bff |
| Deep Forest / deep_forest | dark | #151d19 | #0e1512 | #1c2822 | #285a42 | #45b882 |
| Ocean / ocean | dark | #0f1c25 | #09131a | #152631 | #145877 | #38b6f0 |
| Rosé Night / rose_night | dark | #1e1519 | #150e11 | #281c22 | #662a45 | #f06aa9 |
| AMOLED / amoled | dark | #000000 | #000000 | #161616 | #1f4270 | #5ea8ff |

Use a small typed static registry; every map supplies ALL existing semantic token
keys. For named maps: surface/rail=windowBg, canvas=chatBg,
selected/rail-active/control-bg/thread-avatar-surface=windowBgOver, rail-hover is
a fixed mix of windowBg/windowBgOver. Use source text/date inks as preferred
foregrounds; adjust foreground/border contrast against actual fills when needed,
not the palette fills. Keep complete independent dark/light role maps for
danger/warning/status, overlays and avatar-tone pairs. Preserve per-bubble
ink/muted/accent and quote/attachment/action focus behavior. Compatibility maps
are copied unchanged, not reconstructed through these new rules.

Choosing a palette preserves the current accent RGB and non-null bubble colors;
null bubbles follow the chosen palette defaults. Do not infer whether an RGB was
custom/default or silently apply the palette's native accent. An optional explicit
Use palette accent action may set that literal RGB; it adds no automatic mode.
Both incoming and outgoing bubbles stay on the same left edge.

## Eight suggestions and accent boundaries

Read legacy ACCENT_NAMES/DAY_ACCENTS/NIGHT_ACCENTS/TINTED_ACCENTS as constants.
Order is Blue, Green, Pink, Orange, Purple, Red, Slate, Yellow. Exactly eight
suggestions plus the existing custom RGB picker; persist only the selected RGB:

* Light names + compatibility light: `#45bce7 #52b440 #d46c99 #df8a49 #9978c8 #c55245 #687b98 #dea922`.
* Night + compatibility dark: `#58bfe8 #466f42 #aa6084 #a46d3c #917bbd #ab5149 #697b97 #9b834b`.
* Other six named dark palettes: `#60a8e7 #4e9c57 #ca7896 #cc925c #a58ed2 #d27570 #7b8799 #cbac67`.

Changing palettes changes suggestions, not the current accent. RGB outside its
current eight is Custom; never snap to nearest or preserve a hidden preset index.
Accent changes affect ONLY accent/derived readable accent ink/text and per-bubble
accent roles. For the same palette/overrides, all surface/rail/canvas/selection
fills, both bubble fills/ordinary inks/metadata inks, avatars and semantic status
colors stay byte-identical. Selection may use accent borders/focus over its
unchanged neutral fill. Do not port colorize, tint, lifted backgrounds or HSB.

## UI and required verification

Group12 named choices into light/dark. If a compatibility ID is loaded, display a
truthful selected Classic dark/light option until an explicit named selection;
never label the old map Night/Day. All controls, palette/swatch labels and notices
have RU/EN catalog entries. Swatches have text, selected state and keyboard access.
Use the existing preview draft/explicit Save/Restore defaults/Cancel flow, including
zero-account settings and375×667 dialog scrolling. Preserve current message/reply/
file/unknown-job state, selected topic and search/action receipts; no rekey or
native/history restart on appearance changes.

Set CSS color-scheme and existing data-theme to the registry's light/dark MODE;
put the actual ThemeId in data-palette. Never assign night_green as color-scheme.

Cloud checks: version1 read/no write, explicit CAS version2 upgrade of only own
key, all14 IDs/strict version enums/duplicate fields/unknown future preservation,
u64 exhaustion/conflict/lost reply/reset and actual worker drain/storage failure.
All14 maps have identical complete token-key sets; eight presets + custom black/
white preserve neutral/bubble/metadata fills and readable controls/focus; each
bubble override changes only that bubble's roles. Actual browser screenshots and
computed styles cover every named map, RU/EN,375×667, persistence/preview/Cancel,
zero accounts, left alignment and existing drafts/selected topic/search/jobs.

No Auto/system following, tint/HSB/lift, custom theme save/rename/delete/import/
export, wallpaper/image/blur/dim, corner-radius/avatar-shape/colorful-reply claims
in this batch. Keep these as explicit rebuild gaps. Isolated implementation and source review are authorized; no local heavy checks/
deps or real accounts/data.
