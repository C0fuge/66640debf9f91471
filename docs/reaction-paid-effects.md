# Paid reactions and reaction effects

Implementation notes for integration. This source batch does not establish a
passing integration gate or authorize use of a real Telegram account.

## Existing protocol boundary

The existing API 1.16 / schema 16 methods remain unchanged:

- `reactions.paid_balance(account_id)` returns Telegram's reported whole-Star
  balance and `XTR`. An absent or fractional value is unknown, never rounded.
- `reactions.paid(account_id, chat_id, message_id, count, anonymous)` requires
  an explicit positive amount and explicit anonymity in this implementation.
  The plugin rechecks the current eligible broadcast-channel post before its
  single original send. A later message read is not a payment receipt.
- `reactions.effect(account_id, key)` resolves the matching Telegram reaction
  document. Unsupported keys or animation features are refused explicitly.

The native application narrows these protocol methods to the captured original
account owner, chat, message and current capability. UI inputs do not supply a
cache filename or switch the owner of an existing confirmation or media session.

## Native and UI boundary

The existing Tauri `core_request` gateway carries four new App operations:

| Operation | Input scope | Evidence returned |
| --- | --- | --- |
| `getPaidReactionBalance` | Exact thread and message | Reported whole-Star balance and `XTR` |
| `refreshMessagePaidReaction` | Same target, explicit count and anonymity | Expiring confirmation token and exact cost |
| `sendMessagePaidReaction` | Same target, session, token, count and anonymity | Original matched receipt and reaction snapshot |
| `openMessageReactionEffect` | Same target, reaction session/context and key | Guarded cached-media session descriptor |

These are required on `CoreOperations`. `CoreClient` keeps optional compatibility
methods; the UI also requires the live `paid.react` or `reactions.effects`
capability before exposing an action. No new standalone Tauri command or public
protocol/schema revision is introduced.

## Payment interaction

Opening a panel does not spend Stars. The user chooses an amount and anonymity,
requests a fresh cost review, then separately confirms that exact cost and post.
The confirmation is bounded, expires, and is consumed before mutation admission.
A lost, malformed or mismatched send response is uncertain; the UI must not retry
that payment automatically or report acceptance. Neither balances nor payment
acceptance are inferred from optimistic arithmetic.

Only evidence in the original Telegram send response can establish acceptance.
An uncertain target is fenced for the App lifetime, including after panel reopen;
reads do not clear that fence. The fence is ephemeral and does not survive an
application restart. Balances shown afterwards require a distinct read. Synthetic tests must keep
network connections disabled and use isolated accounts and storage.

## Reaction animation contract

The effect source is Telegram's `AvailableReaction.effect_animation` document
for the requested ordinary emoji. It is not a generated imitation or a generic
star animation. The plugin bounds the compressed download and decompressed JSON;
the native cached-media service independently validates the supported shape-only
animation before issuing a private session descriptor. The UI obtains bytes only
through the existing guarded cached-media route, and closing or invalidating the
anchor revokes access.

The supported subset and renderer must agree: finite bounded dimensions, frame
rate, duration, layer/shape counts and keyframes; shape layers only; no external
assets, expressions, scripts, fonts or images. Unsupported content is unavailable,
not an accepted animation. This is the contract to share with the Telegram media
lane when integrating custom-emoji TGS support.

## Verification

Heavy Rust, browser and full application suites remain deferred until integration.
Manual visual inspection was attempted with a synthetic-only preview, but the
sandbox refused the local listener and the browser host was unavailable. No
visual acceptance is claimed; inspect the new panel and effect viewer at integration.
The existing compact baseline report could not be fetched in this worktree;
missing report evidence does not establish success. Focused checks: UI TypeScript checking passed with exact cached dependencies in
an isolated `/tmp` tree. Eighteen focused UI checks passed (eleven existing
ordinary-reaction checks, four paid checks, three animation checks). Seventeen
focused Telegram checks passed. Changed Rust sources passed parser-only checks;
the new Rust regressions have not been executed. Whitespace checks passed.
The local sandbox blocks asyncio's wake-up socket writes. A bounded test-only
heartbeat allows executor completion callbacks to settle while preserving the
real asynchronous cache publisher; production publication code is unchanged.

## File boundaries

- `plugins/telegram/telegram_plugin/paid_reactions.py`, `reaction_effects.py`,
  `plugin.py`, `raw_transport.py`: pinned Telegram reads, single-send original
  transport evidence, handlers and capabilities.
- `crates/ch-app/src/reaction_actions.rs`, `metadata_actions.rs`, `wire.rs`,
  `bridge.rs`: original App admission, confirmation consumption, receipt matching
  and anchored effect acquisition.
- `crates/ch-app/src/cached_media.rs` and `cached_media/reaction_effect.rs`:
  purpose session, complete shape validation and guarded bytes.
- `app/ui/src/core/` and `components/thread/`: required operations, compatibility
  gate, exact cost review, explicit send and bounded effect player.
- Synthetic regressions live beside the existing plugin, App and UI tests.
