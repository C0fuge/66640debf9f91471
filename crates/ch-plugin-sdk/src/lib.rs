//! Rust SDK for Contact Hub plugins (plugin API v1.17.0, `docs/plugin-api.md`).
//!
//! A plugin is a child process speaking NDJSON JSON-RPC 2.0 on stdio. This crate does the
//! protocol work so the author only writes platform code:
//!
//! - **Transport** (§2): framing with the 16 MiB limit, requests and notifications in both
//!   directions, out-of-order responses, a stdin reader on its own thread so `ping` is always
//!   answered, stdout written by one task, nothing else ever touching stdout.
//! - **Lifecycle** (§4): `initialize` (API version and capabilities), `ping`, `shutdown`,
//!   `account.start`/`account.stop` with `status` events and the "no events after stop" rule.
//! - **Dispatch** (§11, §13, §14): handlers per method with typed params from
//!   [`ch_protocol::methods`]; `METHOD_NOT_FOUND`, `NOT_SUPPORTED`, `UNKNOWN_ACCOUNT` and
//!   `INVALID_PARAMS` answered for you, including the capability-gated parameters from the
//!   registry's `gated_params` ([`ch_protocol::MethodInfo::missing_capabilities`], §14.2);
//!   handler errors ([`PluginError`]) normalised to spec error objects.
//! - **Cancellation and timeouts** (§11.0, §4.6): every handler gets a [`Call`] whose token
//!   fires on `$/cancelRequest`, on the method's timeout from [`ch_protocol::METHODS`] (reset by
//!   [`Call::progress`]), and on `account.stop`.
//! - **Events** (§10, §16): [`Account`] has a typed emitter for every event; [`Host`] emits any
//!   [`ch_protocol::Event`] and sends events as acknowledged requests (at most 4 in flight).
//!   Events emitted during `account.start` are held until its reply (§4.2).
//!   `Conversation`, `Topic` and `Message` are merge-updated: send only the fields that
//!   changed ([`builders`]: `Conversation::new(id, kind).with_unread_count(3)`).
//! - **Plugin → core requests** (§12): [`Account::set_secret`], [`Account::delete_secret`],
//!   [`Host::request`], with the registry's timeout (`$/cancelRequest` and `TIMEOUT` on expiry).
//! - **Auth and settings** (§6, §7): [`auth::AuthFlow`] and [`Settings`] (with the manifest's
//!   `settings_schema` defaults filled in).
//! - **Tests**: [`testing::FakeCore`] plays the core over in-memory pipes or a child process.
//!
//! API1.6 adds only the optional `members.preview_admin` registry entry (60 seconds),
//! [`ch_protocol::methods::AdminRights`] and its strict pair params/result. All eleven
//! result fields are required; six nullable observations remain explicit null even in
//! nested typed serialization. Existing DTO null policies and `members.set_admin` stay.
//! The SDK checks the primary `members.admin.preview` declaration/handler. Implementers
//! must additionally enforce actual core API1.6+, all three exact boolean members/admin
//! keys, negotiated methods and original connected account evidence. A registry entry
//! grants no platform/native/App authority and activates no UI; API1.5 peers stay compatible.
//!
//! API1.7 adds pure `join_requests.preview_answer` (60 seconds), closed selected-pair
//! params and an exact ten-field result. Five required nullable observations survive nested typed
//! serialization; `requested_at` uses RFC3339 Timestamp. The primary boolean
//! `join_requests.preview` declaration requires its handler but issues no authority.
//! Implementers additionally require actual core API major 1/minor >=7, compatible
//! advertised version, all three registered/negotiated list/preview/answer methods,
//! both exact boolean `join_requests` keys and the original connected running account.
//! Frozen list/answer DTOs, old capability meanings and API1.6 features stay unchanged.
//! No native/App/UI feature or verified support count is enabled by this foundation.
//!
//! API1.8 adds only the closed `group.preview_photo`/`sources.group_photo` contracts,
//! exact `group.photo.upload` parameter object and optional narrow pre-final error
//! detail. [`ch_protocol::group_photo`] supplies pure raw/typed validators and
//! parent-fact comparison helpers, with required explicit source nulls in nested
//! serialization. No Core source service, permit, IO, automatic callback, Native
//! advertisement, App/UI upload or verified support count is enabled. Actual
//! host/plugin major1/minor>=8 and original runtime ownership must gate activation.
//! Frozen API1.7 removal and unrelated DTO/error codecs remain unchanged.
//!
//! API1.9 adds pure closed `group.preview_create` (60s, no progress), literal
//! boolean `group.create.preview`, required explicit preview nulls and optional
//! creation refusal syntax. [`ch_protocol::group_create`] supplies strict raw
//! preview/error/envelope decoders, fixed-message syntax matchers and declaration
//! checks. New preview admission precedes Value decoding; serialized handler
//! results validate before Value conversion. Frozen group.create and unrelated
//! photo/error/null policies remain unchanged. Validators return DTOs only: actual
//! original request correlation, sender/task settlement and private refusal
//! evidence belong to future Native/Host consumers. No Native/Core/App/UI
//! activation or verified support count follows from this foundation.
//!
//! Runtime: tokio (ADR 0001). See `examples/echo.rs` for a complete minimal plugin.

//! API1.10 adds only pure `group.preview_join_by_link`, its literal boolean
//! capability, required-null six-field preview, and optional join refusal syntax.
//! Raw preview admission/result validation precedes generic Value decoding; the
//! globally open final join DTO remains frozen. `ch_protocol::group_join` exposes
//! separate strict final-profile codecs and fixed-message refusal matchers.
//! Serializable DTOs grant no attempt ownership, Native proof, original response
//! correlation or actual settlement authority. Registry arithmetic is 127 plugin
//! plus 3 host contracts; cloud/runtime acceptance and consumer work remain pending.

//! API1.11 adds pure `clear_history` syntax helpers and typed optional fields on
//! existing clear-history params/results and capability parameters. Closed final
//! profiles validate original proof/read/boundary scalar syntax and compare the
//! returned tuple before broad result projection; bare Empty is never a profile ACK.
//! The closed original getter helper and seven-field metadata preserve required nulls.
//! Ordinary getters and old clear calls retain their broad meanings. Declaration
//! checks require original major1/minor>=11 versions and the exact reviewed capability.
//! No serializable DTO or helper grants private proof ownership, expiry, dispatch or
//! settlement authority. No Native/Host/Core/App/UI activation or database migration
//! is included.

//! API1.12 adds dedicated `ch_protocol::profile_update` syntax for reviewed own
//! name/bio updates, exact capability and optional refusal detail. Raw reviewed
//! params and original read/result tuples validate before broad projection;
//! required metadata nulls remain separate from unchanged ordinary Profile nulls.
//! These codecs create no original owner, proof, native ACK or settlement authority.
//! No Native/Host/App/UI feature activation or inventory promotion is implied.

//! API1.13 adds dedicated `ch_protocol::chat_leave` syntax for reviewed original
//! self leave with explicit delete:false. Exact capability/read/review/ACK syntax
//! validates before broad Conversation/Empty projection; all six metadata fields
//! remain required. Generic omitted/null/false/true delete behavior stays frozen.
//! These values grant no private original owner, human consent, ACK or settlement.

//! API1.14 registers read-only `chats.preview_pinned_order` and adds pure
//! `ch_protocol::pinned_order` syntax/correlation. Original preview/review bytes
//! are checked before generic Value decoding; exact result tuples and complete
//! preview syntax are checked before Empty projection. Broad unreviewed setter
//! params and optional-null/default empty ACKs retain their meaning. These DTOs
//! never grant original account, roster, writer, receive or settlement authority.

//! API1.15 adds `folders.preview_rules` and exact reviewed `folders.set_rules`
//! syntax before generic map/DTO projection. Original reference vector counts
//! stay read-only; final changes never accept counts or target overrides.
//! Exact declarations and original read/final tuple/selector correlation are
//! enforced, while unreviewed broad FolderRules/default Empty/optional-null ACK
//! compatibility stays frozen. These values grant no Native/Host authority.

//! API1.16 adds original reviewed current-session sign-out syntax and strict
//! optional cleanup callback correlation. Both preview and final require the
//! original API/declarations/registered handlers; explicit nullable self remains
//! distinct from omission. Legacy unreviewed AccountParams/Empty and optional-null
//! ACKs stay compatible. Codec values grant no original session/key cleanup or
//! lifecycle continuation authority; actual Host/Native completion owns it.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod auth;
pub mod builders;
pub mod error;
mod host;
mod plugin;
mod settings;
pub mod testing;
mod transport;

pub use ch_protocol;
pub use error::{EmitError, HandlerResult, PluginError, ResultExt, SdkError};
pub use host::{Account, Call, Host, MAX_ACKED_IN_FLIGHT};
pub use plugin::{Plugin, PluginBuilder};
pub use settings::Settings;
pub use tokio_util::sync::CancellationToken;

/// Install a `tracing` subscriber that writes to **stderr** (stdout is reserved for protocol
/// frames, §2.1), at the level in `CH_LOG_LEVEL` (default `info`). Call once at startup;
/// later calls do nothing.
pub fn init_logging() {
    let level = match std::env::var(ch_protocol::env::LOG_LEVEL).as_deref() {
        Ok("error") => tracing::Level::ERROR,
        Ok("warn") => tracing::Level::WARN,
        Ok("debug") => tracing::Level::DEBUG,
        Ok("trace") => tracing::Level::TRACE,
        _ => tracing::Level::INFO,
    };
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(level)
        .try_init();
}

/// Everything a typical plugin needs: `use ch_plugin_sdk::prelude::*;`.
pub mod prelude {
    pub use crate::auth::AuthFlow;
    pub use crate::builders::{
        ContactExt, ConversationExt, DraftExt, FolderExt, MessageExt, TopicExt,
    };
    pub use crate::error::{self, EmitError, HandlerResult, PluginError, ResultExt, SdkError};
    pub use crate::{Account, Call, CancellationToken, Host, Plugin, PluginBuilder, Settings};
    pub use ch_protocol::dto::*;
    pub use ch_protocol::events::{AccountState, AvatarKind, TransferDirection};
    pub use ch_protocol::methods::*;
    pub use ch_protocol::{
        Capabilities, Empty, ErrorCode, ErrorObject, Event, Id, RequestId, Timestamp,
    };
}
