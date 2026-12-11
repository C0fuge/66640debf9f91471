//! The plugin definition ([`PluginBuilder`]) and the protocol loop ([`Plugin::run`]).

use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use ch_protocol::methods::{
    AccountParams, AccountStartParams, InitializeParams, InitializeResult, PingResult,
};
use ch_protocol::{
    API_VERSION, ApiVersion, CANCEL_METHOD, CallDirection, CancelParams, Capabilities,
    DEFAULT_TIMEOUT_SECONDS, ErrorCode, ErrorObject, METHODS, REQUIRED_METHODS, RequestId,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use tokio::io::{AsyncRead, AsyncWrite, BufReader};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::error::{self, PluginError, SdkError};
use crate::host::{Account, AccountInner, Call, Host, Shared, lock};
use crate::transport::{FrameReader, Incoming, stdin_reader, writer_task};

type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;
type Handler = Arc<dyn Fn(Call<Value>) -> BoxFuture<Result<Value, PluginError>> + Send + Sync>;
type InitHook = Arc<dyn Fn(&InitializeParams) -> Result<(), PluginError> + Send + Sync>;
type StartHook = Arc<dyn Fn(Account) -> BoxFuture<Result<(), PluginError>> + Send + Sync>;
type StopHook = Arc<dyn Fn(Account) -> BoxFuture<()> + Send + Sync>;

/// Methods the SDK answers itself; registering a handler for one is a definition error.
const BUILT_IN: &[&str] = &[
    "initialize",
    "shutdown",
    "ping",
    "account.start",
    "account.stop",
];

/// How long `shutdown` waits for every account's stop hook before answering anyway (its own
/// timeout is 10 s, spec §4.6).
const SHUTDOWN_STOP_BUDGET: Duration = Duration::from_secs(8);
/// How long EOF on stdin waits for in-flight requests to finish and be answered (§2.5).
const EOF_DRAIN_BUDGET: Duration = Duration::from_secs(3);
/// How long EOF on stdin then waits for stop hooks (the process must exit within 5 s, §2.5).
const EOF_STOP_BUDGET: Duration = Duration::from_millis(1500);

/// Builds a [`Plugin`]: its version, capabilities, lifecycle hooks and method handlers.
///
/// The SDK itself answers `initialize` (API version and capabilities), `ping` (from a task no
/// platform I/O can block), `shutdown`, and `account.start`/`account.stop` (bookkeeping,
/// `status` events, the "no events after stop" gate); your hooks run inside the last two.
///
/// ```no_run
/// use ch_plugin_sdk::prelude::*;
///
/// # async fn f() -> Result<(), SdkError> {
/// PluginBuilder::new()
///     .version("0.1.0")
///     .on_account_start(|acct: Account| async move { acct.connected(None)?; Ok(()) })
///     .method("messages.fetch_recent", |_c: Call<MessagesFetchRecentParams>| async move {
///         Ok(PagedMessagesResult::default())
///     })
///     .method("messages.send", |_c: Call<MessagesSendParams>| async move {
///         Err::<MessageResult, _>(error::flood_wait(30))
///     })
///     .build()?
///     .run_stdio()
///     .await
/// # }
/// ```
pub struct PluginBuilder {
    version: Option<String>,
    caps: Capabilities,
    handlers: HashMap<String, Handler>,
    on_init: Option<InitHook>,
    on_start: Option<StartHook>,
    on_stop: Option<StopHook>,
    cancel_grace: Duration,
}

impl Default for PluginBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl PluginBuilder {
    /// An empty definition.
    pub fn new() -> Self {
        Self {
            version: None,
            caps: Capabilities::new(),
            handlers: HashMap::new(),
            on_init: None,
            on_start: None,
            on_stop: None,
            cancel_grace: Duration::from_secs(2),
        }
    }

    /// The plugin's own version, reported as `plugin_version` in `initialize`.
    pub fn version(mut self, version: impl Into<String>) -> Self {
        self.version = Some(version.into());
        self
    }

    /// Declare a capability with default parameters (spec §14). Every method it gates must
    /// have a handler, or [`PluginBuilder::build`] fails.
    pub fn capability(mut self, key: impl AsRef<str>) -> Self {
        self.caps.enable(key);
        self
    }

    /// Declare a capability with a parameter object (`{"max": 10}`, or a typed
    /// `ch_protocol::capabilities` params struct).
    pub fn capability_with<T: Serialize>(mut self, key: impl AsRef<str>, params: &T) -> Self {
        self.caps.enable_with(key, params);
        self
    }

    /// Runs on `initialize` after the SDK has parsed the core's params. Return an error only
    /// for reasons other than the API version (an unusable `plugin_dir`, say): a different
    /// major is answered normally and the core decides (§4.1, §18); the SDK logs a warning.
    pub fn on_initialize<F>(mut self, f: F) -> Self
    where
        F: Fn(&InitializeParams) -> Result<(), PluginError> + Send + Sync + 'static,
    {
        self.on_init = Some(Arc::new(f));
        self
    }

    /// Runs inside `account.start`. It MUST return fast, without waiting for the network
    /// (§4.2): spawn the connection on a task holding the [`Account`] and report through
    /// `status`. Return `INVALID_PARAMS` (see [`crate::Settings`]) for unusable settings.
    ///
    /// Events emitted before the `{}` response (from the hook or from tasks it spawned) are
    /// queued and sent right after it, in order (§4.2: no event before the reply); if none of
    /// them is a `status`, the SDK puts `status: connecting` first. So do not await
    /// [`Account::emit_acked`] here: its request only goes out after the hook returns.
    pub fn on_account_start<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(Account) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), PluginError>> + Send + 'static,
    {
        self.on_start = Some(Arc::new(move |a| Box::pin(f(a))));
        self
    }

    /// Runs inside `account.stop` (and for every account on `shutdown`/EOF), after the
    /// account's token has been cancelled. Close sockets and flush the session here; events
    /// can still be emitted until it returns. Then the SDK emits `status: disconnected` and
    /// refuses every later event for the account.
    pub fn on_account_stop<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(Account) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.on_stop = Some(Arc::new(move |a| Box::pin(f(a))));
        self
    }

    /// Handle core → plugin method `name` with typed params `P` and result `R`, normally the
    /// `ch_protocol::methods` types (`MessagesSendParams` → `MessagesSendResult`).
    ///
    /// Before the handler runs, the SDK answers: `NOT_SUPPORTED` when the method's capability
    /// (from [`ch_protocol::METHODS`]) is not declared, or when a capability-gated parameter
    /// (the registry's `gated_params`, §14.2: `silent`, `schedule_at`, `reply_to.quote_text`,
    /// …) is present without its capability; `UNKNOWN_ACCOUNT` when `account_id` is not
    /// started; `INVALID_PARAMS` when the params do not decode. A handler that panics yields
    /// `INTERNAL`. `R` must serialise to an object; `()` becomes `{}`.
    ///
    /// A name the registry does not list is a vendor method and must be
    /// `x-<plugin id>.<name>` (§12.3); [`PluginBuilder::build`] rejects anything else.
    pub fn method<P, R, F, Fut>(mut self, name: &str, f: F) -> Self
    where
        P: DeserializeOwned + Send + 'static,
        R: Serialize + Send + 'static,
        F: Fn(Call<P>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<R, PluginError>> + Send + 'static,
    {
        let comment_send = name == "messages.send";
        let replies_list = name == "replies.list";
        let sign_out_final = name == "account.sign_out";
        let sign_out_preview = name == "account.preview_sign_out";
        let folder_final = name == "folders.set_rules";
        let folder_preview = name == "folders.preview_rules";
        let pinned_final = name == "chats.reorder_pinned";
        let pinned_preview = name == "chats.preview_pinned_order";
        let leave_final = name == "chats.leave";
        let own_final = name == "profile.update";
        let own_read = name == "profile.get";
        let clear_final = name == "chats.clear_history";
        let clear_read = name == "chats.get";
        let photo_preview = name == "group.preview_photo";
        let create_preview = name == "group.preview_create";
        let join_preview = name == "group.preview_join_by_link";
        let h: Handler = Arc::new(
            move |call: Call<Value>| -> BoxFuture<Result<Value, PluginError>> {
                if comment_send && call.params.get("comment_review").is_some()
                    && let Err(e) = ch_protocol::comments::validate_send_params(&call.params.to_string())
                {
                    return Box::pin(std::future::ready(Err(params_error(&e))));
                }
                let original_review = if clear_final {
                    call.params.get("review").cloned()
                } else {
                    None
                };
                let own_review = if own_final {call.params.get("review").cloned()} else {None};
                let leave_review = if leave_final {call.params.get("review").cloned()} else {None};
                if leave_review.is_some() && let Err(e) = ch_protocol::chat_leave::decode_profile_params(&call.params.to_string()) {
                    return Box::pin(std::future::ready(Err(params_error(&e))));
                }
                let sign_out_review = if sign_out_final {call.params.get("review").cloned()} else {None};
                if sign_out_preview || sign_out_review.is_some() {
                    let raw=call.params.to_string();
                    let valid=if sign_out_preview {ch_protocol::sign_out::decode_read_params(&raw).map(|_|())}
                        else {ch_protocol::sign_out::decode_profile_params(&raw).map(|_|())};
                    if let Err(e)=valid {return Box::pin(std::future::ready(Err(params_error(&e))));}
                    if !matches!(&call.id,RequestId::Number(n) if *n>0) {
                        return Box::pin(std::future::ready(Err(error::invalid_params("id","positive original sign-out RPC ID required"))));
                    }
                }
                let folder_review = if folder_final {call.params.get("review").cloned()} else {None};
                let original_folder_id = call.params.get("folder_id").and_then(Value::as_str).map(str::to_owned);
                if folder_preview || folder_review.is_some() {
                    let raw = call.params.to_string();
                    let valid = if folder_preview {ch_protocol::folder_rules::decode_read_params(&raw).map(|_|())}
                        else {ch_protocol::folder_rules::decode_profile_params(&raw).map(|_|())};
                    if let Err(e) = valid {return Box::pin(std::future::ready(Err(params_error(&e))));}
                    if !matches!(&call.id, RequestId::Number(n) if *n > 0) {
                        return Box::pin(std::future::ready(Err(error::invalid_params("id", "positive original folder rules RPC ID required"))));
                    }
                }
                let pinned_review = if pinned_final {call.params.get("review").cloned()} else {None};
                if pinned_preview || pinned_review.is_some() {
                    let raw = call.params.to_string();
                    let valid = if pinned_preview {ch_protocol::pinned_order::decode_read_params(&raw).map(|_|())}
                        else {ch_protocol::pinned_order::decode_profile_params(&raw).map(|_|())};
                    if let Err(e) = valid {return Box::pin(std::future::ready(Err(params_error(&e))));}
                }
                if (pinned_preview || pinned_review.is_some()) && !matches!(&call.id, RequestId::Number(n) if *n > 0) {
                    return Box::pin(std::future::ready(Err(error::invalid_params("id", "positive original pinned order RPC ID required"))));
                }
                let original_read_id = call.id.clone();
                match call.try_map(|v| serde_json::from_value::<P>(v)) {
                    Err(e) => Box::pin(std::future::ready(Err(params_error(&e)))),
                    Ok(call) => {
                        let fut = f(call);
                        Box::pin(async move {
                            let result = fut.await?;
                            if replies_list {
                                let raw = serde_json::to_string(&result)
                                    .map_err(|_| error::internal("invalid replies result"))?;
                                if raw != "null" {
                                    ch_protocol::comments::validate_replies_list_result(&raw)
                                        .map_err(|_| error::internal("invalid discussion root result"))?;
                                }
                                let value: Value = serde_json::from_str(&raw)
                                    .map_err(|_| error::internal("invalid replies result"))?;
                                result_object(value)
                            } else if sign_out_preview || sign_out_final {
                                let raw=serde_json::to_string(&result).map_err(|_|error::internal("invalid sign-out result"))?;
                                if raw=="null" && sign_out_review.is_none() && !sign_out_preview {return result_object(result);}
                                if sign_out_preview {
                                    let value=ch_protocol::sign_out::decode_preview_result(&raw).map_err(|_|error::internal("invalid original sign-out self"))?;
                                    if value.can_sign_out && !matches!(original_read_id,RequestId::Number(n) if Some(n)==value.read_id) {
                                        return Err(error::internal("original sign-out read ID mismatch"));
                                    }
                                } else if let Some(review)=sign_out_review {
                                    let value=ch_protocol::sign_out::decode_profile_result(&raw).map_err(|_|error::internal("invalid original sign-out ACK"))?;
                                    let ack=value.sign_out;
                                    if serde_json::json!({"proof_id":ack.proof_id,"read_id":ack.read_id})!=review {return Err(error::internal("original sign-out tuple mismatch"));}
                                } else {ch_protocol::sign_out::validate_optional_result(&raw).map_err(|_|error::internal("invalid optional sign-out ACK"))?;}
                                serde_json::from_str(&raw).map_err(|_|error::internal("invalid sign-out result"))
                            } else if folder_preview || folder_final {
                                let raw=serde_json::to_string(&result).map_err(|_|error::internal("invalid folder rules result"))?;
                                if raw=="null" && folder_review.is_none() && !folder_preview {return result_object(result);}
                                if folder_preview {
                                    let value=ch_protocol::folder_rules::decode_preview_result(&raw).map_err(|_|error::internal("invalid original editable folder"))?;
                                    if value.can_edit && (!matches!(original_read_id,RequestId::Number(n) if Some(n)==value.read_id)
                                        || value.folder.as_ref().map(|f|f.folder_id.as_str()) != original_folder_id.as_deref()) {
                                        return Err(error::internal("original folder rules read selector mismatch"));
                                    }
                                } else if let Some(review)=folder_review {
                                    let value=ch_protocol::folder_rules::decode_profile_result(&raw).map_err(|_|error::internal("invalid reviewed folder rules ACK"))?;
                                    let ack=value.folder_rules;
                                    if serde_json::json!({"proof_id":ack.proof_id,"read_id":ack.read_id})!=review {return Err(error::internal("original folder rules tuple mismatch"));}
                                } else {ch_protocol::folder_rules::validate_optional_result(&raw).map_err(|_|error::internal("invalid optional folder rules ACK"))?;}
                                serde_json::from_str(&raw).map_err(|_|error::internal("invalid folder rules result"))
                            } else if pinned_preview || pinned_final {
                                let raw=serde_json::to_string(&result).map_err(|_|error::internal("invalid pinned order result"))?;
                                if raw=="null" && pinned_review.is_none() && !pinned_preview {return result_object(result);}
                                if pinned_preview {
                                    let value=ch_protocol::pinned_order::decode_preview_result(&raw).map_err(|_|error::internal("invalid original pinned roster"))?;
                                    if value.can_reorder && !matches!(original_read_id,RequestId::Number(n) if Some(n)==value.read_id) {
                                        return Err(error::internal("original pinned roster read ID mismatch"));
                                    }
                                } else if let Some(review)=pinned_review {
                                    let value=ch_protocol::pinned_order::decode_profile_result(&raw).map_err(|_|error::internal("invalid reviewed pinned order ACK"))?;
                                    let ack=value.pinned_order;
                                    if serde_json::json!({"proof_id":ack.proof_id,"read_id":ack.read_id})!=review {return Err(error::internal("original pinned order tuple mismatch"));}
                                } else {ch_protocol::pinned_order::validate_optional_result(&raw).map_err(|_|error::internal("invalid optional pinned order ACK"))?;}
                                serde_json::from_str(&raw).map_err(|_|error::internal("invalid pinned order result"))
                            } else if own_read || own_final {
                                let raw = serde_json::to_string(&result)
                                    .map_err(|_| error::internal("invalid own profile result"))?;
                                if raw == "null" && own_review.is_none() {return result_object(result);}
                                if let Some(review) = own_review {
                                    let value = ch_protocol::profile_update::decode_profile_result(&raw)
                                        .map_err(|_| error::internal("invalid reviewed profile result"))?;
                                    let ack = value.profile_update;
                                    if serde_json::json!({"proof_id":ack.proof_id,"read_id":ack.read_id}) != review {
                                        return Err(error::internal("original own profile tuple mismatch"));
                                    }
                                } else if own_final {
                                    ch_protocol::profile_update::validate_optional_result(&raw)
                                        .map_err(|_| error::internal("invalid optional own profile ACK"))?;
                                } else if let Some(metadata) = ch_protocol::profile_update::decode_read_result_metadata(&raw)
                                    .map_err(|_| error::internal("invalid own profile metadata"))?
                                    && metadata.can_edit
                                    && !matches!(original_read_id,ch_protocol::RequestId::Number(n) if Some(n) == metadata.read_id) {
                                        return Err(error::internal("own profile metadata read ID mismatch"));
                                }
                                serde_json::from_str(&raw).map_err(|_| error::internal("invalid own profile result"))
                            } else if leave_final {
                                let raw=serde_json::to_string(&result).map_err(|_|error::internal("invalid leave result"))?;
                                if raw=="null" && leave_review.is_none() {return result_object(result);}
                                if let Some(review)=leave_review {
                                    let value=ch_protocol::chat_leave::decode_profile_result(&raw).map_err(|_|error::internal("invalid reviewed leave result"))?;
                                    let ack=value.chat_leave;
                                    if serde_json::json!({"proof_id":ack.proof_id,"read_id":ack.read_id})!=review {return Err(error::internal("original leave tuple mismatch"));}
                                } else {ch_protocol::chat_leave::validate_optional_result(&raw).map_err(|_|error::internal("invalid optional leave ACK"))?;}
                                serde_json::from_str(&raw).map_err(|_|error::internal("invalid leave result"))
                            } else if clear_read || clear_final {
                                let raw = serde_json::to_string(&result)
                                    .map_err(|_| error::internal("invalid clear result"))?;
                                if raw == "null" && original_review.is_none() {
                                    return result_object(result);
                                }
                                if clear_read && let Some(metadata)=ch_protocol::chat_leave::decode_read_result_metadata(&raw).map_err(|_|error::internal("invalid leave metadata"))?
                                    && metadata.can_leave && !matches!(&original_read_id,ch_protocol::RequestId::Number(n) if Some(*n)==metadata.read_id) {
                                    return Err(error::internal("leave metadata read ID mismatch"));
                                }
                                if let Some(review) = original_review {
                                    let result =
                                        ch_protocol::clear_history::decode_profile_result(&raw)
                                            .map_err(|_| error::internal("invalid clear result"))?;
                                    let ack = &result.clear_history;
                                    let actual = serde_json::json!({"proof_id":ack.proof_id,"read_id":ack.read_id,"boundary_id":ack.boundary_id});
                                    if actual != review {
                                        return Err(error::internal(
                                            "original clear tuple mismatch",
                                        ));
                                    }
                                } else if clear_final {
                                    ch_protocol::clear_history::validate_optional_result(&raw)
                                        .map_err(|_| {
                                            error::internal("invalid optional clear result")
                                        })?;
                                } else if let Some(metadata) =
                                    ch_protocol::clear_history::decode_read_result_metadata(&raw)
                                        .map_err(|_| error::internal("invalid clear metadata"))?
                                    && metadata.can_clear
                                    && !matches!(original_read_id, ch_protocol::RequestId::Number(n) if Some(n) == metadata.read_id)
                                {
                                    return Err(error::internal(
                                        "clear metadata read ID mismatch",
                                    ));
                                }
                                serde_json::from_str(&raw)
                                    .map_err(|_| error::internal("invalid clear result"))
                            } else if join_preview {
                                let raw = serde_json::to_string(&result)
                                    .map_err(|_| error::internal("invalid join preview result"))?;
                                ch_protocol::group_join::decode_preview_result(&raw)
                                    .map_err(|_| error::internal("invalid join preview result"))?;
                                serde_json::from_str(&raw)
                                    .map_err(|_| error::internal("invalid join preview result"))
                            } else if create_preview {
                                let raw = serde_json::to_string(&result)
                                    .map_err(|_| error::internal("invalid creation preview result"))?;
                                ch_protocol::group_create::decode_preview_result(&raw)
                                    .map_err(|_| error::internal("invalid creation preview result"))?;
                                serde_json::from_str(&raw)
                                    .map_err(|_| error::internal("invalid creation preview result"))
                            } else if photo_preview {
                                // Validate the actual serialized result before Value can
                                // discard duplicate fields or raw whitespace.
                                let raw = serde_json::to_string(&result)
                                    .map_err(|_| error::internal("invalid photo result"))?;
                                ch_protocol::group_photo::decode_preview_result(&raw)
                                    .map_err(|_| error::internal("invalid photo result"))?;
                                serde_json::from_str(&raw)
                                    .map_err(|_| error::internal("invalid photo result"))
                            } else {
                                result_object(result)
                            }
                        })
                    }
                }
            },
        );
        self.handlers.insert(name.to_owned(), h);
        self
    }

    /// How long a cancelled handler may keep running (to clean up, or to return a result it
    /// already has) before the SDK drops it and answers `CANCELLED`. Default 2 s.
    pub fn cancel_grace(mut self, grace: Duration) -> Self {
        self.cancel_grace = grace;
        self
    }

    /// Check the definition against the spec's rules and build the plugin:
    /// - the required methods `messages.fetch_recent` and `messages.send` have handlers (§18);
    /// - every declared capability has a handler for every method it gates (§14.2);
    /// - no handler for a built-in or a plugin → core method;
    /// - every method the registry does not list is named `x-<plugin id>.<name>` (§12.3; a
    ///   different id than `CH_PLUGIN_ID` only logs a warning).
    pub fn build(self) -> Result<Plugin, SdkError> {
        let mut problems = Vec::new();
        for m in REQUIRED_METHODS.iter().filter(|m| !BUILT_IN.contains(m)) {
            if !self.handlers.contains_key(*m) {
                problems.push(format!("required method {m} has no handler"));
            }
        }
        for info in METHODS
            .iter()
            .filter(|i| i.direction == CallDirection::CoreToPlugin)
        {
            if let Some(cap) = info.capability
                && self.caps.has(cap)
                && !self.handlers.contains_key(info.name)
            {
                problems.push(format!(
                    "capability {cap} is declared but {} has no handler",
                    info.name
                ));
            }
        }
        for name in self.handlers.keys() {
            if BUILT_IN.contains(&name.as_str()) {
                problems.push(format!(
                    "{name} is handled by the SDK; use the lifecycle hooks"
                ));
            } else if ch_protocol::method(name)
                .is_some_and(|i| i.direction == CallDirection::PluginToCore)
            {
                problems.push(format!("{name} is a plugin → core method"));
            } else if ch_protocol::method(name).is_none() {
                match vendor_prefix(name) {
                    None => problems.push(format!(
                        "{name} is not an API method; a vendor method must be named \
                         x-<plugin id>.<name> (spec §12.3)"
                    )),
                    Some(id) => {
                        if let Ok(own) = std::env::var(ch_protocol::env::PLUGIN_ID)
                            && own != id
                        {
                            tracing::warn!(
                                "vendor method {name} does not use this plugin's id {own:?}"
                            );
                        }
                    }
                }
            }
        }
        if !problems.is_empty() {
            problems.sort();
            return Err(SdkError::Definition(problems.join("; ")));
        }
        Ok(Plugin {
            def: Arc::new(self),
        })
    }
}

/// The plugin id of a vendor method name `x-<id>.<name>` (`^x-[a-z][a-z0-9_]{1,31}\.`).
fn vendor_prefix(name: &str) -> Option<&str> {
    let (id, rest) = name.strip_prefix("x-")?.split_once('.')?;
    let mut chars = id.chars();
    let ok = chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && (2..=32).contains(&id.len())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !rest.is_empty();
    ok.then_some(id)
}

fn params_error(e: &serde_json::Error) -> PluginError {
    error::invalid_params("params", format!("invalid params: {e}"))
}

fn result_object<R: Serialize>(r: R) -> Result<Value, PluginError> {
    match serde_json::to_value(r) {
        Ok(Value::Null) => Ok(Value::Object(Map::new())),
        Ok(v @ Value::Object(_)) => Ok(v),
        Ok(_) => Err(error::internal("handler result is not a JSON object")),
        Err(e) => Err(error::internal(format!("result does not serialise: {e}"))),
    }
}

/// Run a hook or handler on its own task so that a panic becomes `INTERNAL`.
async fn guarded<T: Send + 'static>(
    fut: BoxFuture<Result<T, PluginError>>,
) -> Result<T, PluginError> {
    tokio::spawn(fut)
        .await
        .unwrap_or_else(|e| Err(panicked(&e)))
}

fn panicked(e: &tokio::task::JoinError) -> PluginError {
    tracing::error!("handler failed: {e}");
    error::internal("handler panicked")
}

/// A built plugin. Run it on stdio with [`Plugin::run_stdio`], or on any pipe pair with
/// [`Plugin::run`] (tests).
pub struct Plugin {
    def: Arc<PluginBuilder>,
}

struct Ctx {
    def: Arc<PluginBuilder>,
    host: Host,
    /// Every task answering a request, so EOF can let them finish (§2.5).
    tasks: Tasks,
}

/// Counts the tasks answering requests; [`Tasks::idle`] resolves when none is left.
#[derive(Clone, Default)]
struct Tasks(Arc<(AtomicUsize, Notify)>);

struct TaskGuard(Tasks);

impl Drop for TaskGuard {
    fn drop(&mut self) {
        if (self.0).0.0.fetch_sub(1, Ordering::SeqCst) == 1 {
            (self.0).0.1.notify_waiters();
        }
    }
}

impl Tasks {
    fn spawn(&self, fut: impl Future<Output = ()> + Send + 'static) {
        self.0.0.fetch_add(1, Ordering::SeqCst);
        let guard = TaskGuard(self.clone());
        tokio::spawn(async move {
            let _guard = guard;
            fut.await;
        });
    }

    async fn idle(&self) {
        loop {
            let notified = self.0.1.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.0.0.load(Ordering::SeqCst) == 0 {
                return;
            }
            notified.await;
        }
    }
}

impl Ctx {
    fn shared(&self) -> &Arc<Shared> {
        &self.host.0
    }
}

impl Plugin {
    /// Serve the protocol on the process's stdin/stdout (spec §2.1). Returns after `shutdown`
    /// has been answered, or on EOF; the caller then exits with status 0. Log to stderr only
    /// (see [`crate::init_logging`]).
    pub async fn run_stdio(self) -> Result<(), SdkError> {
        self.run(stdin_reader(), tokio::io::stdout()).await
    }

    /// Serve the protocol on `reader` (the core's requests) and `writer` (to the core).
    ///
    /// Returns `Ok` after `shutdown` has been answered and flushed, or on EOF: requests in
    /// flight get 3 s to finish and be answered (the rest are dropped), then every account is
    /// stopped (§2.5). A frame over 16 MiB is fatal (§2.2).
    pub async fn run<R, W>(self, reader: R, writer: W) -> Result<(), SdkError>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (tx, rx) = mpsc::unbounded_channel();
        let writer = tokio::spawn(writer_task(writer, rx));
        let ctx = Arc::new(Ctx {
            host: Host(Arc::new(Shared::new(tx, self.def.caps.clone()))),
            def: self.def,
            tasks: Tasks::default(),
        });
        let mut reader = FrameReader::new(BufReader::new(reader));
        let (done_tx, mut done_rx) = oneshot::channel::<()>();
        let mut done_tx = Some(done_tx);
        let mut initialized = false;

        let outcome = loop {
            tokio::select! {
                biased;
                _ = &mut done_rx => break Ok(()),
                next = reader.next() => match next {
                    Ok(Incoming::Frame(f)) => ctx.handle_frame(&f, &mut initialized, &mut done_tx),
                    Ok(Incoming::Eof) => {
                        tracing::info!("stdin closed; finishing requests in flight, then stopping");
                        ctx.shared().peer_gone();
                        tokio::select! {
                            _ = ctx.tasks.idle() => {}
                            _ = &mut done_rx => {}
                            _ = tokio::time::sleep(EOF_DRAIN_BUDGET) => {
                                tracing::warn!("requests still running after {EOF_DRAIN_BUDGET:?}; dropping them");
                            }
                        }
                        ctx.stop_all(EOF_STOP_BUDGET).await;
                        break Ok(());
                    }
                    Ok(Incoming::TooLong) => {
                        tracing::error!("incoming frame exceeds 16 MiB; closing");
                        ctx.stop_all(EOF_STOP_BUDGET).await;
                        break Err(SdkError::FrameTooLarge);
                    }
                    Err(e) => {
                        ctx.stop_all(EOF_STOP_BUDGET).await;
                        break Err(SdkError::Io(e));
                    }
                },
            }
        };
        let shared = ctx.shared();
        shared.root.cancel();
        lock(&shared.pending).clear();
        shared.close().await;
        let _ = writer.await;
        outcome
    }
}

impl Ctx {
    fn reply(&self, id: Option<RequestId>, result: Result<Value, PluginError>) {
        match id {
            Some(id) => self.shared().respond(id, result),
            None => {
                let e = error::normalize(result.err().unwrap_or_else(|| error::internal("?")));
                let _ = self
                    .shared()
                    .send(&ch_protocol::Response::<Value>::err(None, e));
            }
        }
    }

    fn handle_frame(
        self: &Arc<Self>,
        frame: &[u8],
        initialized: &mut bool,
        done: &mut Option<oneshot::Sender<()>>,
    ) {
        if let Err(failure) = crate::transport::check_comment_review_frame(frame) {
            self.reply(failure.id, Err(failure.error));
            return;
        }
        if let Err(failure) = crate::transport::check_sign_out_frame(frame) {
            self.reply(failure.id, Err(failure.error));
            return;
        }
        if let Err(failure) = crate::transport::check_folder_rules_frame(frame) {
            self.reply(failure.id, Err(failure.error));
            return;
        }
        if let Err(failure) = crate::transport::check_pinned_order_frame(frame) {
            self.reply(failure.id, Err(failure.error));
            return;
        }
        if let Err(failure) = crate::transport::check_chat_leave_frame(frame) {
            self.reply(failure.id, Err(failure.error));
            return;
        }
        if let Err(failure) = crate::transport::check_profile_update_frame(frame) {
            self.reply(failure.id, Err(failure.error));
            return;
        }
        if let Err(failure) = crate::transport::check_clear_profile_frame(frame) {
            self.reply(failure.id, Err(failure.error));
            return;
        }
        if let Err(failure) = crate::transport::check_join_preview_frame(frame) {
            self.reply(failure.id, Err(failure.error));
            return;
        }
        if let Err(failure) = crate::transport::check_create_preview_frame(frame) {
            self.reply(failure.id, Err(failure.error));
            return;
        }
        if let Err(failure) =
            crate::transport::check_photo_frame(frame, "group.preview_photo", |id| {
                self.shared().expects_photo_source(id)
            })
        {
            if failure.response {
                if let Some(id) = failure.id {
                    self.shared().complete(&id, Err(failure.error));
                }
            } else {
                self.reply(failure.id, Err(failure.error));
            }
            return;
        }
        let v: Value = match serde_json::from_slice(frame) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!("unparseable frame: {e}");
                return self.reply(
                    None,
                    Err(
                        ErrorObject::new(ErrorCode::ParseError, format!("parse error: {e}")).into(),
                    ),
                );
            }
        };
        let Value::Object(mut obj) = v else {
            return self.reply(
                None,
                Err(error::invalid_request(
                    "a frame must be one JSON-RPC object (no batches)",
                )),
            );
        };
        let id = match obj.remove("id") {
            None => None,
            Some(v) => match serde_json::from_value::<RequestId>(v) {
                Ok(id) => Some(id),
                Err(_) if !obj.contains_key("method") => {
                    tracing::warn!(
                        "core reported an error without an id: {:?}",
                        obj.get("error")
                    );
                    return;
                }
                Err(_) => {
                    return self.reply(
                        None,
                        Err(error::invalid_request("id must be a number or a string")),
                    );
                }
            },
        };
        match obj.remove("method") {
            Some(Value::String(method)) => {
                let params = match obj.remove("params") {
                    None | Some(Value::Null) => Value::Object(Map::new()),
                    Some(p @ Value::Object(_)) => p,
                    Some(_) => {
                        if id.is_some() {
                            self.reply(
                                id,
                                Err(error::invalid_params("params", "params must be an object")),
                            );
                        }
                        return;
                    }
                };
                match id {
                    Some(id) => self.dispatch(id, method, params, initialized, done),
                    None if !*initialized => {
                        tracing::warn!("ignoring notification {method} before initialize");
                    }
                    None => self.notification(&method, params),
                }
            }
            Some(_) => self.reply(id, Err(error::invalid_request("method must be a string"))),
            None => match (id, obj.remove("error"), obj.remove("result")) {
                (Some(id), Some(e), _) => {
                    let e = serde_json::from_value::<ErrorObject>(e)
                        .map(PluginError::from)
                        .unwrap_or_else(|_| error::internal("malformed error object"));
                    self.shared().complete(&id, Err(e));
                }
                (Some(id), None, Some(r)) => self.shared().complete(&id, Ok(r)),
                (id, _, _) => self.reply(
                    id,
                    Err(error::invalid_request(
                        "not a request, notification or response",
                    )),
                ),
            },
        }
    }

    fn notification(&self, method: &str, params: Value) {
        if method == CANCEL_METHOD {
            match serde_json::from_value::<CancelParams>(params) {
                Ok(p) => {
                    if let Some(t) = lock(&self.shared().inflight).get(&p.id) {
                        t.cancel();
                    }
                }
                Err(e) => tracing::warn!("bad $/cancelRequest: {e}"),
            }
        } else {
            tracing::debug!("ignoring notification {method}");
        }
    }

    fn dispatch(
        self: &Arc<Self>,
        id: RequestId,
        method: String,
        params: Value,
        initialized: &mut bool,
        done: &mut Option<oneshot::Sender<()>>,
    ) {
        if method == "initialize" {
            if *initialized {
                return self.reply(
                    Some(id),
                    Err(error::invalid_request("initialize was already answered")),
                );
            }
            let r = self.initialize(params);
            *initialized = r.is_ok();
            return self.reply(Some(id), r);
        }
        if !*initialized {
            return self.reply(
                Some(id),
                Err(error::invalid_request(
                    "initialize must be the first request",
                )),
            );
        }
        match method.as_str() {
            "ping" => {
                let busy = self.shared().busy.load(Ordering::Relaxed).then_some(true);
                self.reply(Some(id), result_object(PingResult { busy }));
            }
            "shutdown" => {
                let Some(done) = done.take() else {
                    return self.reply(Some(id), Ok(Value::Object(Map::new())));
                };
                let ctx = self.clone();
                self.tasks.spawn(async move {
                    ctx.stop_all(SHUTDOWN_STOP_BUDGET).await;
                    ctx.reply(Some(id), Ok(Value::Object(Map::new())));
                    let _ = done.send(());
                });
            }
            "account.start" => {
                let ctx = self.clone();
                self.tasks
                    .spawn(async move { ctx.account_start(id, params).await });
            }
            "account.stop" => {
                let ctx = self.clone();
                self.tasks.spawn(async move {
                    let r = match serde_json::from_value::<AccountParams>(params) {
                        Err(e) => Err(params_error(&e)),
                        Ok(p) => match lock(&ctx.shared().accounts).remove(&p.account_id) {
                            None => Err(error::unknown_account(&p.account_id)),
                            Some(inner) => Ok(inner),
                        },
                    };
                    match r {
                        Ok(inner) => {
                            ctx.stop_account(inner).await;
                            ctx.reply(Some(id), Ok(Value::Object(Map::new())));
                        }
                        Err(e) => ctx.reply(Some(id), Err(e)),
                    }
                });
            }
            _ => self.call(id, method, params),
        }
    }

    fn initialize(&self, params: Value) -> Result<Value, PluginError> {
        let p: InitializeParams = serde_json::from_value(params).map_err(|e| params_error(&e))?;
        match ApiVersion::parse(&p.api_version) {
            Ok(v) if v.is_compatible_with(&ApiVersion::current()) => {}
            _ => tracing::warn!(
                "core speaks API {}, this plugin {API_VERSION}; the core decides",
                p.api_version
            ),
        }
        if let Some(hook) = &self.def.on_init {
            hook(&p)?;
        }
        let defaults = crate::settings::manifest_defaults(Path::new(&p.plugin_dir));
        let _ = self.shared().setting_defaults.set(defaults);
        let _ = self.shared().init.set(p);
        result_object(InitializeResult {
            api_version: API_VERSION.to_owned(),
            capabilities: self.def.caps.clone(),
            plugin_version: self.def.version.clone(),
        })
    }

    async fn account_start(self: Arc<Self>, id: RequestId, params: Value) {
        let shared = self.shared();
        let p: AccountStartParams = match serde_json::from_value(params) {
            Ok(p) => p,
            Err(e) => return self.reply(Some(id), Err(params_error(&e))),
        };
        if p.account_id.is_empty() {
            return self.reply(
                Some(id),
                Err(error::invalid_params("account_id", "account_id is empty")),
            );
        }
        let inner = {
            let mut accounts = lock(&shared.accounts);
            if accounts.contains_key(&p.account_id) {
                drop(accounts);
                let msg = format!("account {:?} is already started", p.account_id);
                return self.reply(Some(id), Err(error::invalid_params("account_id", msg)));
            }
            let defaults = shared.setting_defaults.get().cloned().unwrap_or_default();
            let inner = Arc::new(AccountInner::new(p, &defaults, &shared.root));
            accounts.insert(inner.params.account_id.clone(), inner.clone());
            inner
        };
        let account = Account {
            inner: inner.clone(),
            host: self.host.clone(),
        };
        let r = match &self.def.on_start {
            Some(hook) => guarded(hook(account)).await,
            None => Ok(()),
        };
        match r {
            Ok(()) => {
                self.reply(Some(id), Ok(Value::Object(Map::new())));
                inner.open(shared);
            }
            Err(e) => {
                let mut accounts = lock(&shared.accounts);
                if accounts
                    .get(&inner.params.account_id)
                    .is_some_and(|a| Arc::ptr_eq(a, &inner))
                {
                    accounts.remove(&inner.params.account_id);
                }
                drop(accounts);
                inner.token.cancel();
                inner.close_silently();
                self.reply(Some(id), Err(e));
            }
        }
    }

    /// Stop one account that has already been removed from the map.
    async fn stop_account(&self, inner: Arc<AccountInner>) {
        inner.token.cancel();
        if let Some(hook) = &self.def.on_stop {
            let account = Account {
                inner: inner.clone(),
                host: self.host.clone(),
            };
            let fut = hook(account);
            if let Err(e) = tokio::spawn(fut).await {
                tracing::error!("account stop hook failed: {e}");
            }
        }
        inner.close(self.shared());
    }

    async fn stop_all(self: &Arc<Self>, budget: Duration) {
        let all: Vec<_> = lock(&self.shared().accounts)
            .drain()
            .map(|(_, a)| a)
            .collect();
        let mut set = JoinSet::new();
        for inner in all.iter().cloned() {
            let ctx = self.clone();
            set.spawn(async move { ctx.stop_account(inner).await });
        }
        if tokio::time::timeout(budget, set.join_all()).await.is_err() {
            tracing::warn!("account stop hooks did not finish in {budget:?}");
            for inner in &all {
                inner.close(self.shared());
            }
        }
    }

    /// Any method other than the built-ins.
    fn call(self: &Arc<Self>, id: RequestId, method: String, params: Value) {
        let shared = self.shared();
        let info = ch_protocol::method(&method);
        if method == "account.preview_sign_out" || (method == "account.sign_out" && params.get("review").is_some()) {
            let methods:Vec<&str>=self.def.handlers.keys().map(String::as_str).collect();
            let core_api=shared.init.get().map(|p|p.api_version.as_str()).unwrap_or("");
            if !ch_protocol::sign_out::declarations_supported(core_api,API_VERSION,&shared.caps,&methods) {
                return self.reply(Some(id),Err(error::not_supported("sign_out.preview")));
            }
        }
        if method == "folders.preview_rules" || (method == "folders.set_rules" && params.get("review").is_some()) {
            let methods:Vec<&str> = self.def.handlers.keys().map(String::as_str).collect();
            let core_api=shared.init.get().map(|p|p.api_version.as_str()).unwrap_or("");
            if !ch_protocol::folder_rules::declarations_supported(core_api, API_VERSION, &shared.caps, &methods) {
                return self.reply(Some(id), Err(error::not_supported("folders.rules.preview")));
            }
        }
        if let Some(i) = info {
            if i.direction == CallDirection::PluginToCore {
                return self.reply(Some(id), Err(method_not_found(&method)));
            }
            if let Some(cap) = i.capability
                && !shared.caps.has(cap)
            {
                return self.reply(Some(id), Err(error::not_supported(cap)));
            }
            if let Some(g) = i
                .missing_capabilities(&params, |c| shared.caps.has(c))
                .next()
            {
                return self.reply(Some(id), Err(error::not_supported(g.capability)));
            }
        }
        let Some(handler) = self.def.handlers.get(&method).cloned() else {
            let e = match info {
                Some(i) => error::not_supported(i.capability.unwrap_or(i.name)),
                None => method_not_found(&method),
            };
            return self.reply(Some(id), Err(e));
        };
        let account = match params.get("account_id") {
            Some(Value::String(a)) => match lock(&shared.accounts).get(a).cloned() {
                Some(inner) => Some(Account {
                    inner,
                    host: self.host.clone(),
                }),
                None => return self.reply(Some(id), Err(error::unknown_account(a))),
            },
            None if info.is_none() => None,
            _ => {
                return self.reply(
                    Some(id),
                    Err(error::invalid_params(
                        "account_id",
                        "account_id must be a string",
                    )),
                );
            }
        };
        if method == "ghost.apply"
            && let (Some(a), Some(Value::Bool(on))) = (&account, params.get("enabled"))
        {
            a.inner.ghost.store(*on, Ordering::Relaxed);
        }
        let token = match &account {
            Some(a) => a.inner.token.child_token(),
            None => shared.root.child_token(),
        };
        let timeout = Duration::from_secs(
            info.map_or(DEFAULT_TIMEOUT_SECONDS, |i| i.timeout_seconds)
                .into(),
        );
        let reset = Arc::new(Notify::new());
        lock(&shared.inflight).insert(id.clone(), token.clone());
        let call = Call {
            params,
            id: id.clone(),
            method,
            host: self.host.clone(),
            account,
            token: token.clone(),
            reset: reset.clone(),
        };
        let ctx = self.clone();
        self.tasks.spawn(async move {
            let result =
                supervise(handler(call), &token, &reset, timeout, ctx.def.cancel_grace).await;
            lock(&ctx.shared().inflight).remove(&id);
            ctx.reply(Some(id), result);
        });
    }
}

fn method_not_found(method: &str) -> PluginError {
    ErrorObject::new(
        ErrorCode::MethodNotFound,
        format!("unknown method {method}"),
    )
    .into()
}

/// Drive a handler: answer its result; on cancellation give it `grace` to finish, then drop it
/// and answer `CANCELLED`; on the method's timeout (reset by progress) cancel it the same way
/// and answer `TIMEOUT`.
async fn supervise(
    fut: BoxFuture<Result<Value, PluginError>>,
    token: &CancellationToken,
    reset: &Notify,
    timeout: Duration,
    grace: Duration,
) -> Result<Value, PluginError> {
    let mut task = tokio::spawn(fut);
    let mut deadline = tokio::time::Instant::now() + timeout;
    let mut timed_out = false;
    loop {
        tokio::select! {
            r = &mut task => return r.unwrap_or_else(|e| Err(panicked(&e))),
            _ = token.cancelled() => break,
            _ = reset.notified() => deadline = tokio::time::Instant::now() + timeout,
            _ = tokio::time::sleep_until(deadline) => {
                timed_out = true;
                token.cancel();
                break;
            }
        }
    }
    match tokio::time::timeout(grace, &mut task).await {
        Ok(r) => r.unwrap_or_else(|e| Err(panicked(&e))),
        Err(_) => {
            task.abort();
            Err(if timed_out {
                error::timeout("request timed out")
            } else {
                error::cancelled()
            })
        }
    }
}

#[cfg(test)]
mod photo_wire_tests {
    use super::*;
    use crate::error::EmitError;
    use crate::transport::Out;
    use serde_json::json;

    fn context() -> (Arc<Ctx>, mpsc::UnboundedReceiver<Out>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let def = Arc::new(PluginBuilder::new());
        let ctx = Arc::new(Ctx {
            host: Host(Arc::new(Shared::new(tx, def.caps.clone()))),
            def,
            tasks: Tasks::default(),
        });
        (ctx, rx)
    }

    fn source() -> Value {
        json!({"size":1,"sha256":"a".repeat(64),"format":"png_rgb8_square_v1","width":160,"height":160})
    }

    fn result() -> Value {
        json!({"path":"/synthetic/stage/bytes","source":source(),"review_context":null,"bytes_base64":null,"remaining_ms":600000})
    }

    async fn frame(rx: &mut mpsc::UnboundedReceiver<Out>) -> Value {
        match rx.recv().await.unwrap() {
            Out::Frame(bytes) => serde_json::from_slice(&bytes).unwrap(),
            Out::Close(_) => panic!("unexpected close"),
        }
    }

    #[tokio::test]
    async fn actual_frame_path_rejects_duplicate_and_unknown_preview_params() {
        let (ctx, mut rx) = context();
        let mut initialized = true;
        let mut done = None;
        for params in [
            r#"{"account_id":"a","chat_id":"group","path":"/synthetic/stage/bytes","path":"/foreign"}"#,
            r#"{"account_id":"a","chat_id":"group","path":"/synthetic/stage/bytes","extra":null}"#,
            r#"{"account_id":"a","chat_id":"group"}"#,
            r#"{"account_id":"a","chat_id":"group","path":"\u0000"}"#,
        ] {
            let raw = format!(
                r#"{{"jsonrpc":"2.0","id":41,"method":"group.preview_photo","params":{params}}}"#
            );
            ctx.handle_frame(raw.as_bytes(), &mut initialized, &mut done);
            assert_eq!(
                frame(&mut rx).await["error"]["data"]["code"],
                "INVALID_PARAMS"
            );
        }
        let params = r#"{"account_id":"a","chat_id":"group","path":"/synthetic/stage/bytes"}"#;
        for members in [
            r#""id":41"#,
            r#""jsonrpc":"2.0""#,
            r#""jsonrpc":"1.0","id":41"#,
            r#""jsonrpc":2.0,"id":41"#,
            r#""jsonrpc":"2.0","id":41,"extra":null"#,
            r#""jsonrpc":"2.0","id":41,"result":{}"#,
            r#""jsonrpc":"2.0","id":41,"error":{}"#,
            r#""jsonrpc":"2.0","id":null"#,
            r#""jsonrpc":"2.0","id":0"#,
            r#""jsonrpc":"2.0","id":-1"#,
            r#""jsonrpc":"2.0","id":"41""#,
            r#""jsonrpc":"2.0","id":41.0"#,
            r#""jsonrpc":"2.0","id":41,"\u0069d":42"#,
            r#""jsonrpc":"2.0","id":41,"\u006dethod":"secrets.set""#,
        ] {
            let raw = format!(r#"{{"method":"group.preview_photo",{members},"params":{params}}}"#);
            ctx.handle_frame(raw.as_bytes(), &mut initialized, &mut done);
            assert_eq!(
                frame(&mut rx).await["error"]["data"]["code"],
                "INVALID_PARAMS"
            );
        }
        // A valid envelope reaches the ordinary capability gate.
        let valid = format!(
            r#"{{"jsonrpc":"2.0","id":41,"method":"group.preview_photo","params":{params}}}"#
        );
        ctx.handle_frame(valid.as_bytes(), &mut initialized, &mut done);
        assert_eq!(
            frame(&mut rx).await["error"]["data"]["code"],
            "NOT_SUPPORTED"
        );
        // Frozen API1.7 removal stays under its existing capability/DTO handling.
        ctx.handle_frame(br#"{"jsonrpc":"2.0","id":42,"method":"group.edit_photo","params":{"account_id":"a","chat_id":"group","path":null,"old":1,"old":2}}"#, &mut initialized, &mut done);
        assert_eq!(
            frame(&mut rx).await["error"]["data"]["code"],
            "NOT_SUPPORTED"
        );
        assert!(rx.try_recv().is_err()); // no implicit source request or upload
    }

    #[tokio::test]
    async fn actual_callback_correlation_checks_original_raw_result_before_value() {
        let mut bad = Vec::new();
        let raw = result().to_string();
        bad.push(format!("{},\"remaining_ms\":1}}", &raw[..raw.len() - 1]));
        let mut extra = result();
        extra["extra"] = Value::Null;
        bad.push(extra.to_string());
        let mut missing = result();
        missing.as_object_mut().unwrap().remove("review_context");
        bad.push(missing.to_string());
        let mut mixed = result();
        mixed["review_context"] = json!("b".repeat(32));
        bad.push(mixed.to_string());
        let mut base64 = result();
        base64["review_context"] = json!("b".repeat(32));
        base64["bytes_base64"] = json!("YR==");
        bad.push(base64.to_string());
        let mut descriptor = result();
        descriptor["source"]["size"] = json!(true);
        bad.push(descriptor.to_string());
        bad.push(format!(
            "{}{} }}",
            &raw[..raw.len() - 1],
            " ".repeat(1_572_864)
        ));
        bad.push(format!("{}{}", " ".repeat(1_572_864), raw));
        let mut envelopes: Vec<_> = bad
            .into_iter()
            .map(|body| (format!(r#""jsonrpc":"2.0","result":{body}"#), false))
            .collect();
        envelopes.extend(
            [
                format!(r#""result":{raw}"#),
                format!(r#""jsonrpc":"1.0","result":{raw}"#),
                format!(r#""jsonrpc":null,"result":{raw}"#),
                format!(r#""jsonrpc":"2.0","result":{raw},"extra":null"#),
                format!(r#""jsonrpc":"2.0","result":{raw},"\u0069d":99999"#),
                format!(r#""jsonrpc":"2.0","result":{raw},"\u006asonrpc":"1.0""#),
            ]
            .map(|envelope| (envelope, false)),
        );
        envelopes.push((
            format!(r#""jsonrpc":"2.0","result":{raw},"method":"secrets.set","params":{{}}"#),
            true,
        ));
        for (envelope, unrelated_request) in envelopes {
            let (ctx, mut rx) = context();
            let host = ctx.host.clone();
            let pending = tokio::spawn(async move {
                host.request::<_, Value>(
                    "sources.group_photo",
                    &json!({"account_id":"a","parent_request_id":41}),
                )
                .await
            });
            let sent = frame(&mut rx).await;
            assert_eq!(sent["method"], "sources.group_photo");
            let id = &sent["id"];
            let mut initialized = true;
            let mut done = None;
            let foreign = format!(r#"{{"id":99999,{envelope}}}"#);
            ctx.handle_frame(foreign.as_bytes(), &mut initialized, &mut done);
            assert!(!pending.is_finished());
            if unrelated_request {
                assert!(frame(&mut rx).await.get("error").is_some());
            }
            let raw = format!(r#"{{"id":{id},{envelope}}}"#);
            ctx.handle_frame(raw.as_bytes(), &mut initialized, &mut done);
            assert!(matches!(
                pending.await.unwrap(),
                Err(EmitError::Rejected(_))
            ));
            // Stale frames return to the ordinary response/request policy.
            ctx.handle_frame(raw.as_bytes(), &mut initialized, &mut done);
            if unrelated_request {
                assert!(frame(&mut rx).await.get("error").is_some());
            }
            assert!(rx.try_recv().is_err());
        }
    }

    #[test]
    fn actual_source_request_encoding_checks_closed_raw_envelope() {
        for (index, members) in [
            r#""jsonrpc":"2.0","id":41"#,
            r#""id":41"#,
            r#""jsonrpc":"1.0","id":41"#,
            r#""jsonrpc":"2.0","id":41,"extra":null"#,
            r#""jsonrpc":"2.0","id":41,"result":{}"#,
            r#""jsonrpc":"2.0","id":41,"\u006dethod":"secrets.set""#,
        ]
        .into_iter()
        .enumerate()
        {
            let raw = serde_json::value::RawValue::from_string(format!(
                r#"{{"method":"sources.group_photo",{members},"params":{{"account_id":"a","parent_request_id":41}}}}"#
            )).unwrap();
            assert_eq!(crate::transport::encode(&raw).is_ok(), index == 0);
        }
    }

    #[tokio::test]
    async fn callback_nulls_roundtrip_and_strict_parent_rejection_use_real_host_request() {
        let (ctx, mut rx) = context();
        for parent in [
            json!(true),
            json!(0),
            json!(-1),
            json!(1.0),
            json!("41"),
            json!(9223372036854775808_u64),
        ] {
            let rejected = ctx
                .host
                .request::<_, Value>(
                    "sources.group_photo",
                    &json!({"account_id":"a","parent_request_id":parent}),
                )
                .await;
            assert!(matches!(rejected, Err(EmitError::Rejected(_))));
            assert!(rx.try_recv().is_err());
        }
        let host = ctx.host.clone();
        let pending = tokio::spawn(async move {
            host.request::<_, Value>(
                "sources.group_photo",
                &json!({"account_id":"a","parent_request_id":41}),
            )
            .await
        });
        let sent = frame(&mut rx).await;
        assert_eq!(sent["params"]["parent_request_id"], 41);
        let response = json!({"jsonrpc":"2.0","id":sent["id"],"result":result()});
        ctx.handle_frame(response.to_string().as_bytes(), &mut true, &mut None);
        assert_eq!(pending.await.unwrap().unwrap(), result());
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn correlated_source_error_keeps_existing_envelope_policy() {
        let (ctx, mut rx) = context();
        let host = ctx.host.clone();
        let pending = tokio::spawn(async move {
            host.request::<_, Value>(
                "sources.group_photo",
                &json!({"account_id":"a","parent_request_id":41}),
            )
            .await
        });
        let sent = frame(&mut rx).await;
        // Existing errors keep their generic envelope policy, even with a result.
        let response = json!({"id":sent["id"],"extra":null,"result":result(),"error":{"code":-32601,"message":"synthetic unchanged error"}});
        ctx.handle_frame(response.to_string().as_bytes(), &mut true, &mut None);
        assert!(matches!(
            pending.await.unwrap(),
            Err(EmitError::Rejected(_))
        ));
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn registered_preview_result_checks_actual_serialization_before_value() {
        let valid = json!({"context":"b".repeat(32),"title":"Synthetic group","kind":"supergroup","current":"absent","operation":"set","source":source()}).to_string();
        let mut bodies = vec![valid.clone()];
        bodies.push(format!(
            "{},\"operation\":\"set\"}}",
            &valid[..valid.len() - 1]
        ));
        bodies.push(format!(
            "{}{} }}",
            &valid[..valid.len() - 1],
            " ".repeat(131072)
        ));
        let mut unsafe_title: Value = serde_json::from_str(&valid).unwrap();
        unsafe_title["title"] = json!("bad\u{202e}title");
        bodies.push(unsafe_title.to_string());
        for (index, body) in bodies.into_iter().enumerate() {
            let builder =
                PluginBuilder::new().method("group.preview_photo", move |_: Call<Value>| {
                    let raw = serde_json::value::RawValue::from_string(body.clone()).unwrap();
                    async move { Ok(raw) }
                });
            let (ctx, _rx) = context();
            let call = Call {
                params: json!({}),
                id: RequestId::Number(41),
                method: "group.preview_photo".into(),
                host: ctx.host.clone(),
                account: None,
                token: CancellationToken::new(),
                reset: Arc::new(Notify::new()),
            };
            let answer = builder.handlers["group.preview_photo"](call).await;
            assert_eq!(answer.is_ok(), index == 0);
        }
    }

    #[test]
    fn nested_source_nulls_survive_actual_frame_serialization() {
        #[derive(serde::Serialize)]
        struct Wrapper {
            sources: Vec<ch_protocol::group_photo::SourcesGroupPhotoResult>,
        }
        let source = ch_protocol::group_photo::decode_source_result(&result().to_string()).unwrap();
        let wrapped = Wrapper {
            sources: vec![source],
        };
        let encoded =
            crate::transport::encode(&ch_protocol::Response::ok(RequestId::Number(41), wrapped))
                .unwrap();
        let value: Value = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(value["result"]["sources"][0], result());
    }

    #[tokio::test]
    async fn unrelated_pending_method_keeps_old_result_policy() {
        let (ctx, mut rx) = context();
        let host = ctx.host.clone();
        let pending = tokio::spawn(async move {
            host.request::<_, Value>(
                "secrets.set",
                &json!({"account_id":"a","key":"synthetic","value":"synthetic"}),
            )
            .await
        });
        let sent = frame(&mut rx).await;
        let raw = result().to_string();
        let body = format!("{},\"remaining_ms\":1}}", &raw[..raw.len() - 1]);
        let response = format!(r#"{{"id":{},"result":{body},"extra":null}}"#, sent["id"]);
        ctx.handle_frame(response.as_bytes(), &mut true, &mut None);
        let mut expected = result();
        expected["remaining_ms"] = json!(1);
        assert_eq!(pending.await.unwrap().unwrap(), expected);
    }
}

#[cfg(test)]
mod creation_wire_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn original_preview_admission_rejects_closed_duplicates_and_padding_only_on_new_path() {
        let good = r#"{"account_id":"synthetic","title":"Study","user_id":"42"}"#;
        let request = |body: &str| {
            format!(r#"{{"jsonrpc":"2.0","id":1,"method":"group.preview_create","params":{body}}}"#)
        };
        assert!(crate::transport::check_create_preview_frame(request(good).as_bytes()).is_ok());
        for body in [
            good.replace("\"title\":", "\"title\":\"Other\",\"title\":"),
            good.replace("\"title\":", "\"extra\":null,\"title\":"),
            format!("{}{}", " ".repeat(131072), good),
        ] {
            assert!(
                crate::transport::check_create_preview_frame(request(&body).as_bytes()).is_err()
            );
        }
        let bad_envelope = request(good).replace("\"id\":1", "\"id\":1,\"\\u0069d\":1");
        assert!(crate::transport::check_create_preview_frame(bad_envelope.as_bytes()).is_err());
        assert!(crate::transport::check_create_preview_frame(br#"{"jsonrpc":"2.0","id":1,"method":"group.create","params":{"account_id":"a","title":"x","user_ids":[],"kind":null,"about":null,"extra":1,"extra":2}}"#).is_ok());
    }

    #[tokio::test]
    async fn result_validates_original_serialization_before_generic_value() {
        let good=json!({"title":"Study","user_id":"42","user_label":null,"kind":null,"auto_delete_seconds":null,"can_create":false}).to_string();
        let mut missing: Value = serde_json::from_str(&good).unwrap();
        missing.as_object_mut().unwrap().remove("user_label");
        for (index, body) in [
            good.clone(),
            good.replace(
                "\"can_create\":false",
                "\"can_create\":false,\"can_create\":false",
            ),
            missing.to_string(),
            good.replace("\"can_create\":false", "\"can_create\":true"),
            format!("{}{} }}", &good[..good.len() - 1], " ".repeat(131072)),
        ]
        .into_iter()
        .enumerate()
        {
            let builder =
                PluginBuilder::new().method("group.preview_create", move |_: Call<Value>| {
                    let raw = serde_json::value::RawValue::from_string(body.clone()).unwrap();
                    async move { Ok(raw) }
                });
            let (tx, _rx) = mpsc::unbounded_channel();
            let host = Host(Arc::new(Shared::new(tx, Default::default())));
            let call = Call {
                params: json!({}),
                id: RequestId::Number(1),
                method: "group.preview_create".into(),
                host,
                account: None,
                token: CancellationToken::new(),
                reset: Arc::new(Notify::new()),
            };
            assert_eq!(
                builder.handlers["group.preview_create"](call).await.is_ok(),
                index == 0
            );
        }
    }
}

#[cfg(test)]
mod join_wire_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn original_preview_admission_rejects_closed_duplicates_and_padding_only_on_new_path() {
        let good = r#"{"account_id":"synthetic","link":"https://t.me/+Synthetic"}"#;
        let request = |body: &str| {
            format!(r#"{{"jsonrpc":"2.0","id":1,"method":"group.preview_join_by_link","params":{body}}}"#)
        };
        assert!(crate::transport::check_join_preview_frame(request(good).as_bytes()).is_ok());
        for body in [
            good.replace("\"link\":", "\"link\":\"Other\",\"link\":"),
            good.replace("\"link\":", "\"extra\":null,\"link\":"),
            format!("{}{}", " ".repeat(131072), good),
        ] {
            assert!(
                crate::transport::check_join_preview_frame(request(&body).as_bytes()).is_err()
            );
        }
        let bad_envelope = request(good).replace("\"id\":1", "\"id\":1,\"\\u0069d\":1");
        assert!(crate::transport::check_join_preview_frame(bad_envelope.as_bytes()).is_err());
        assert!(crate::transport::check_join_preview_frame(br#"{"jsonrpc":"2.0","id":1,"method":"group.join_by_link","params":{"account_id":"a","link":"frozen syntax","extra":1,"extra":2}}"#).is_ok());
    }

    #[tokio::test]
    async fn result_validates_original_serialization_before_generic_value() {
        let good=json!({"chat_id":null,"title":null,"about":null,"kind":null,"state":"unavailable","can_join":false}).to_string();
        let mut missing: Value = serde_json::from_str(&good).unwrap();
        missing.as_object_mut().unwrap().remove("about");
        for (index, body) in [
            good.clone(),
            good.replace(
                "\"can_join\":false",
                "\"can_join\":false,\"can_join\":false",
            ),
            missing.to_string(),
            good.replace("\"can_join\":false", "\"can_join\":true"),
            format!("{}{} }}", &good[..good.len() - 1], " ".repeat(131072)),
        ]
        .into_iter()
        .enumerate()
        {
            let builder =
                PluginBuilder::new().method("group.preview_join_by_link", move |_: Call<Value>| {
                    let raw = serde_json::value::RawValue::from_string(body.clone()).unwrap();
                    async move { Ok(raw) }
                });
            let (tx, _rx) = mpsc::unbounded_channel();
            let host = Host(Arc::new(Shared::new(tx, Default::default())));
            let call = Call {
                params: json!({}),
                id: RequestId::Number(1),
                method: "group.preview_join_by_link".into(),
                host,
                account: None,
                token: CancellationToken::new(),
                reset: Arc::new(Notify::new()),
            };
            assert_eq!(
                builder.handlers["group.preview_join_by_link"](call).await.is_ok(),
                index == 0
            );
        }
    }
}

#[cfg(test)]
mod clear_history_wire_tests {
    use super::*;
    use serde_json::json;
    fn review() -> Value {
        json!({"proof_id":"a".repeat(64),"read_id":41,"boundary_id":"7"})
    }
    fn params() -> Value {
        json!({"account_id":"synthetic","chat_id":"42","revoke":false,"topic_id":null,"review":review()})
    }
    #[test]
    fn actual_raw_admission_scans_all_original_params_before_generic_value() {
        let raw = json!({"jsonrpc":"2.0","id":42,"method":"chats.clear_history","params":params()})
            .to_string();
        assert!(crate::transport::check_clear_profile_frame(raw.as_bytes()).is_ok());
        for bad in [
            raw.replace("\"id\":42", "\"id\":42,\"\\u0069d\":42"),
            raw.replace("\"params\":", "\"params\":{},\"params\":"),
            format!("{},\"params\":{{}}}}", &raw[..raw.len() - 1]),
            raw.replace("\"review\":", "\"review\":null,\"review\":"),
            raw.replace("\"read_id\":41", "\"read_id\":4.1e1"),
        ] {
            assert!(crate::transport::check_clear_profile_frame(bad.as_bytes()).is_err());
        }
        assert!(crate::transport::check_clear_profile_frame(br#"{"jsonrpc":"2.0","id":"old","method":"chats.clear_history","params":{"account_id":"a","chat_id":"local:old","revoke":null,"topic_id":null,"future":1,"future":2}}"#).is_ok());
    }
    #[tokio::test]
    async fn actual_handler_result_validates_raw_before_value_or_empty_projection() {
        let good=json!({"clear_history":{"version":1,"proof_id":"a".repeat(64),"read_id":41,"boundary_id":"7"}}).to_string();
        for (index, body) in [
            good.clone(),
            "{}".into(),
            good.replace("\"read_id\":41", "\"read_id\":42"),
            good.replace("\"version\":1", "\"version\":true"),
            good.replace(
                "\"clear_history\":",
                "\"clear_history\":{},\"clear_history\":",
            ),
            good.replace("\"read_id\":41", "\"read_id\":4.1e1"),
        ]
        .into_iter()
        .enumerate()
        {
            let builder =
                PluginBuilder::new().method("chats.clear_history", move |_: Call<Value>| {
                    let raw = serde_json::value::RawValue::from_string(body.clone()).unwrap();
                    async move { Ok(raw) }
                });
            let (tx, _rx) = mpsc::unbounded_channel();
            let host = Host(Arc::new(Shared::new(tx, Default::default())));
            let call = Call {
                params: params(),
                id: RequestId::Number(42),
                method: "chats.clear_history".into(),
                host,
                account: None,
                token: CancellationToken::new(),
                reset: Arc::new(Notify::new()),
            };
            assert_eq!(
                builder.handlers["chats.clear_history"](call).await.is_ok(),
                index == 0
            );
        }
    }
    #[tokio::test]
    async fn actual_read_result_rejects_bad_matrix_and_wrong_read_id_before_projection() {
        let metadata = json!({"version":1,"can_clear":false,"kind":null,"boundary_id":null,"peer_label":null,"proof_id":null,"read_id":null});
        let good =
            json!({"conversation":{"ext":{"telegram":{"clear_history":metadata}}}}).to_string();
        for (index, body) in [
            good.clone(),
            good.replace("\"read_id\":null", "\"read_id\":41"),
            good.replace("\"version\":1", "\"version\":1.0"),
            good.replace("\"proof_id\":null,", ""),
        ]
        .into_iter()
        .enumerate()
        {
            let builder = PluginBuilder::new().method("chats.get", move |_: Call<Value>| {
                let raw = serde_json::value::RawValue::from_string(body.clone()).unwrap();
                async move { Ok(raw) }
            });
            let (tx, _rx) = mpsc::unbounded_channel();
            let host = Host(Arc::new(Shared::new(tx, Default::default())));
            let call = Call {
                params: json!({"account_id":"synthetic","chat_id":"42"}),
                id: RequestId::Number(41),
                method: "chats.get".into(),
                host,
                account: None,
                token: CancellationToken::new(),
                reset: Arc::new(Notify::new()),
            };
            assert_eq!(
                builder.handlers["chats.get"](call).await.is_ok(),
                index == 0
            );
        }
    }
}

#[cfg(test)]
mod profile_update_wire_tests {
    use super::*;
    use serde_json::json;
    fn params()->Value {json!({"account_id":"synthetic","review":{"proof_id":"a".repeat(64),"read_id":41},"bio":""})}
    #[test]
    fn original_reviewed_admission_precedes_generic_collapse() {
        let raw=json!({"jsonrpc":"2.0","id":42,"method":"profile.update","params":params()}).to_string();
        assert!(crate::transport::check_profile_update_frame(raw.as_bytes()).is_ok());
        for bad in [raw.replace("\"params\":","\"params\":{},\"params\":"),raw.replace("\"review\":","\"review\":null,\"review\":"),raw.replace("\"read_id\":41","\"read_id\":4.1e1")] {assert!(crate::transport::check_profile_update_frame(bad.as_bytes()).is_err());}
        assert!(crate::transport::check_profile_update_frame(br#"{"jsonrpc":"2.0","id":"legacy","method":"profile.update","params":{"account_id":"a","username":null,"future":1,"future":2}}"#).is_ok());
    }
    #[tokio::test]
    async fn actual_handler_validates_reviewed_ack_and_raw_read_metadata_before_value() {
        let ack=json!({"profile":{"user_id":"7","display_name":"Synthetic"},"profile_update":{"version":1,"proof_id":"a".repeat(64),"read_id":41}}).to_string();
        for (index,body) in [ack.clone(),"{}".into(),ack.replace("\"read_id\":41","\"read_id\":42"),ack.replace("\"profile_update\":","\"profile_update\":null,\"profile_update\":")].into_iter().enumerate() {
            let builder=PluginBuilder::new().method("profile.update",move|_:Call<Value>|{let raw=serde_json::value::RawValue::from_string(body.clone()).unwrap();async move {Ok(raw)}});
            let (tx,_rx)=mpsc::unbounded_channel();let host=Host(Arc::new(Shared::new(tx,Default::default())));
            let call=Call {params:params(),id:RequestId::Number(42),method:"profile.update".into(),host,account:None,token:CancellationToken::new(),reset:Arc::new(Notify::new())};
            assert_eq!(builder.handlers["profile.update"](call).await.is_ok(),index==0);
        }
        let good=json!({"profile":{"user_id":"7","display_name":"Synthetic","ext":{"telegram":{"profile_update":{"version":1,"can_edit":false,"proof_id":null,"read_id":null,"fields":null}}}}});
        let mut missing_fields = good.clone();
        assert!(missing_fields["profile"]["ext"]["telegram"]["profile_update"]
            .as_object_mut().unwrap().remove("fields").is_some());
        let good = good.to_string();
        for (index,body) in [good.clone(),good.replace("\"read_id\":null","\"read_id\":41"),missing_fields.to_string()].into_iter().enumerate() {
            if index != 0 { assert_ne!(body, good, "malformed metadata fixture {index} must differ"); }
            let builder=PluginBuilder::new().method("profile.get",move|_:Call<Value>|{let raw=serde_json::value::RawValue::from_string(body.clone()).unwrap();async move {Ok(raw)}});
            let (tx,_rx)=mpsc::unbounded_channel();let host=Host(Arc::new(Shared::new(tx,Default::default())));
            let call=Call {params:json!({"account_id":"synthetic"}),id:RequestId::Number(41),method:"profile.get".into(),host,account:None,token:CancellationToken::new(),reset:Arc::new(Notify::new())};
            assert_eq!(builder.handlers["profile.get"](call).await.is_ok(),index==0,"metadata fixture {index}");
        }
    }
}

#[cfg(test)]
#[path = "comment_wire_tests.rs"]
mod comment_wire_tests;

#[cfg(test)]
mod chat_leave_wire_tests {
    use super::*;
    use serde_json::json;
    fn params()->Value {json!({"account_id":"synthetic","chat_id":"-7","delete":false,"review":{"proof_id":"a".repeat(64),"read_id":41}})}
    #[test]
    fn reviewed_leave_admission_precedes_generic_collapse_and_preserves_legacy() {
        let raw=json!({"jsonrpc":"2.0","id":42,"method":"chats.leave","params":params()}).to_string();
        assert!(crate::transport::check_chat_leave_frame(raw.as_bytes()).is_ok());
        for bad in [raw.replace("\"params\":","\"params\":{},\"params\":"),raw.replace("\"review\":","\"review\":null,\"review\":"),raw.replace("\"read_id\":41","\"read_id\":4.1e1"),raw.replace("\"delete\":false","\"delete\":true")] {
            assert_ne!(bad,raw);assert!(crate::transport::check_chat_leave_frame(bad.as_bytes()).is_err());
        }
        assert!(crate::transport::check_chat_leave_frame(br#"{"jsonrpc":"2.0","id":"legacy","method":"chats.leave","params":{"account_id":"a","chat_id":"-7","delete":null,"future":1,"future":2}}"#).is_ok());
    }
    #[tokio::test]
    async fn actual_leave_handler_validates_original_ack_before_value_and_generic_empty() {
        let ack=json!({"chat_leave":{"version":1,"proof_id":"a".repeat(64),"read_id":41}}).to_string();
        for (index,body) in [ack.clone(),"{}".into(),json!({"chat_leave":null}).to_string(),ack.replace("\"read_id\":41","\"read_id\":42"),ack.replace("\"chat_leave\":","\"chat_leave\":null,\"chat_leave\":")].into_iter().enumerate() {
            if index!=0 {assert_ne!(body,ack,"invalid ACK fixture {index} must differ");}
            let builder=PluginBuilder::new().method("chats.leave",move|_:Call<Value>|{let raw=serde_json::value::RawValue::from_string(body.clone()).unwrap();async move {Ok(raw)}});
            let (tx,_rx)=mpsc::unbounded_channel();let host=Host(Arc::new(Shared::new(tx,Default::default())));
            let call=Call {params:params(),id:RequestId::Number(42),method:"chats.leave".into(),host,account:None,token:CancellationToken::new(),reset:Arc::new(Notify::new())};
            assert_eq!(builder.handlers["chats.leave"](call).await.is_ok(),index==0,"ACK fixture {index}");
        }
    }
    #[tokio::test]
    async fn actual_unreviewed_handler_preserves_typed_empty_and_raw_null_for_all_delete_forms() {
        fn call(params:Value)->Call<Value> {
            let (tx,_rx)=mpsc::unbounded_channel();
            let host=Host(Arc::new(Shared::new(tx,Default::default())));
            Call {params,id:RequestId::Number(42),method:"chats.leave".into(),host,account:None,
                token:CancellationToken::new(),reset:Arc::new(Notify::new())}
        }
        for delete in [None,Some(Value::Null),Some(json!(false)),Some(json!(true))] {
            let mut params=json!({"account_id":"synthetic","chat_id":"-7"});
            if let Some(value)=delete {params["delete"]=value;}
            let typed=PluginBuilder::new().method("chats.leave",|_:Call<Value>|async {
                Ok(ch_protocol::methods::ChatsLeaveResult::default())
            });
            assert_eq!(typed.handlers["chats.leave"](call(params.clone())).await.unwrap(),json!({}));
            for (body,expected) in [
                ("{}",Some(json!({}))),
                (r#"{"chat_leave":null}"#,Some(json!({"chat_leave":null}))),
                (r#"{"chat_leave":{}}"#,None),
                (r#"{"chat_leave":null,"chat_leave":null}"#,None),
                (r#"{"chat_leave":null,"chat_\u006ceave":null}"#,None),
            ] {
                let raw=PluginBuilder::new().method("chats.leave",move|_:Call<Value>| {
                    let value=serde_json::value::RawValue::from_string(body.into()).unwrap();
                    async move {Ok(value)}
                });
                let result=raw.handlers["chats.leave"](call(params.clone())).await;
                if let Some(expected)=expected {assert_eq!(result.unwrap(),expected,"{body}");}
                else {assert!(result.is_err(),"nonnull malformed or duplicate optional ACK: {body}");}
            }
        }
    }
    #[tokio::test]
    async fn actual_read_handler_validates_required_nulls_title_kind_and_original_read_id() {
        let off=json!({"version":1,"can_leave":false,"kind":null,"peer_label":null,"proof_id":null,"read_id":null});
        let on=json!({"version":1,"can_leave":true,"kind":"basicGroup","peer_label":"Synthetic","proof_id":"a".repeat(64),"read_id":41});
        let body=|meta:Value|json!({"conversation":{"id":"-7","kind":"group","title":"Synthetic","ext":{"telegram":{"chat_leave":meta}}}});
        let good=body(off.clone());let active=body(on.clone());
        let mut missing=good.clone();assert!(missing["conversation"]["ext"]["telegram"]["chat_leave"].as_object_mut().unwrap().remove("kind").is_some());
        let mut wrong_id=on;wrong_id["read_id"]=json!(42);
        let mut wrong_title=active.clone();wrong_title["conversation"]["title"]=json!("Other");
        let mut wrong_kind=active.clone();wrong_kind["conversation"]["kind"]=json!("channel");
        for (index,body) in [good.to_string(),active.to_string(),missing.to_string(),body(wrong_id).to_string(),wrong_title.to_string(),wrong_kind.to_string(),good.to_string().replace("\"chat_leave\":","\"chat_leave\":null,\"chat_leave\":")].into_iter().enumerate() {
            if index>=2 {assert_ne!(body,good.to_string(),"invalid read fixture {index} must differ");assert_ne!(body,active.to_string());}
            let builder=PluginBuilder::new().method("chats.get",move|_:Call<Value>|{let raw=serde_json::value::RawValue::from_string(body.clone()).unwrap();async move {Ok(raw)}});
            let (tx,_rx)=mpsc::unbounded_channel();let host=Host(Arc::new(Shared::new(tx,Default::default())));
            let call=Call {params:json!({"account_id":"synthetic","chat_id":"-7"}),id:RequestId::Number(41),method:"chats.get".into(),host,account:None,token:CancellationToken::new(),reset:Arc::new(Notify::new())};
            assert_eq!(builder.handlers["chats.get"](call).await.is_ok(),index<2,"read fixture {index}");
        }
    }
}

#[cfg(test)]
mod pinned_order_wire_tests {
    use super::*;
    use serde_json::json;
    fn params()->Value {json!({"account_id":"synthetic","folder_id":null,"chat_ids":["8","-7"],"review":{"proof_id":"a".repeat(64),"read_id":41}})}
    fn call(method:&str,params:Value,id:i64)->Call<Value> {
        let (tx,_rx)=mpsc::unbounded_channel();
        let host=Host(Arc::new(Shared::new(tx,Default::default())));
        Call {params,id:RequestId::Number(id),method:method.into(),host,account:None,token:CancellationToken::new(),reset:Arc::new(Notify::new())}
    }
    #[test]
    fn original_raw_admission_selects_all_ancestors_before_collapse() {
        let raw=json!({"jsonrpc":"2.0","id":42,"method":"chats.reorder_pinned","params":params()}).to_string();
        assert!(crate::transport::check_pinned_order_frame(raw.as_bytes()).is_ok());
        for bad in [raw.replace("\"params\":","\"params\":{},\"params\":"),raw.replace("\"review\":","\"review\":null,\"review\":"),raw.replace("\"read_id\":41","\"read_id\":4.1e1"),raw.replace("\"method\":","\"method\":\"ping\",\"method\":"),raw.replace("\"folder_id\":null","\"folder_id\":0")] {
            assert_ne!(bad,raw);assert!(crate::transport::check_pinned_order_frame(bad.as_bytes()).is_err());
        }
        let preview=json!({"jsonrpc":"2.0","id":41,"method":"chats.preview_pinned_order","params":{"account_id":"synthetic","folder_id":null}}).to_string();
        for bad in [preview.replace("\"params\":","\"params\":{},\"params\":"),preview.replace("\"folder_id\":null","\"folder_id\":\"0\""),preview.replace("\"id\":41","\"id\":true")] {
            assert_ne!(bad,preview);assert!(crate::transport::check_pinned_order_frame(bad.as_bytes()).is_err());
        }
        assert!(crate::transport::check_pinned_order_frame(br#"{"jsonrpc":"2.0","id":"legacy","method":"chats.reorder_pinned","params":{"account_id":"a","chat_ids":[],"folder_id":"custom","future":1,"future":2}}"#).is_ok());
    }
    #[tokio::test]
    async fn actual_reviewed_handler_requires_exact_nonnull_original_ack_before_value() {
        let ack=json!({"pinned_order":{"version":1,"proof_id":"a".repeat(64),"read_id":41}}).to_string();
        for (index,body) in [ack.clone(),"{}".into(),"null".into(),r#"{"pinned_order":null}"#.into(),ack.replace("\"read_id\":41","\"read_id\":42"),ack.replace("\"pinned_order\":","\"pinned_order\":null,\"pinned_order\":"),ack.replace("\"read_id\":41","\"read_id\":41,\"read_\\u0069d\":41")].into_iter().enumerate() {
            if index>0 {assert_ne!(body,ack);}
            let builder=PluginBuilder::new().method("chats.reorder_pinned",move|_:Call<Value>| {
                let raw=serde_json::value::RawValue::from_string(body.clone()).unwrap();async move {Ok(raw)}
            });
            assert_eq!(builder.handlers["chats.reorder_pinned"](call("chats.reorder_pinned",params(),42)).await.is_ok(),index==0,"ACK {index}");
        }
        let typed=PluginBuilder::new().method("chats.reorder_pinned",|_:Call<Value>|async {Ok(ch_protocol::methods::ChatsReorderPinnedResult::default())});
        assert!(typed.handlers["chats.reorder_pinned"](call("chats.reorder_pinned",params(),42)).await.is_err());
    }
    #[tokio::test]
    async fn actual_broad_handler_preserves_folders_typed_default_and_raw_nullable_empty() {
        for folder in [None,Some(Value::Null),Some(json!("custom"))] {
            let mut params=json!({"account_id":"synthetic","chat_ids":[],"future":true});
            if let Some(value)=folder {params["folder_id"]=value;}
            let typed=PluginBuilder::new().method("chats.reorder_pinned",|_:Call<ch_protocol::methods::ChatsReorderPinnedParams>|async {Ok(ch_protocol::methods::ChatsReorderPinnedResult::default())});
            assert_eq!(typed.handlers["chats.reorder_pinned"](call("chats.reorder_pinned",params.clone(),42)).await.unwrap(),json!({}));
            for (body,expected) in [("null",Some(json!({}))),("{}",Some(json!({}))),(r#"{"pinned_order":null}"#,Some(json!({"pinned_order":null}))),(r#"{"pinned_order":{}}"#,None),(r#"{"pinned_order":null,"pinned_\u006frder":null}"#,None)] {
                let builder=PluginBuilder::new().method("chats.reorder_pinned",move|_:Call<Value>| {
                    let raw=serde_json::value::RawValue::from_string(body.into()).unwrap();async move {Ok(raw)}
                });
                let actual=builder.handlers["chats.reorder_pinned"](call("chats.reorder_pinned",params.clone(),42)).await;
                if let Some(expected)=expected {assert_eq!(actual.unwrap(),expected);} else {assert!(actual.is_err(),"{body}");}
            }
        }
    }
    #[tokio::test]
    async fn actual_preview_handler_checks_complete_roster_required_nulls_and_original_id() {
        let off=json!({"version":1,"can_reorder":false,"items":[],"proof_id":null,"read_id":null});
        let on=json!({"version":1,"can_reorder":true,"items":[{"chat_id":"-7","label":"Group","kind":"basicGroup"},{"chat_id":"8","label":"Human","kind":"user"}],"proof_id":"a".repeat(64),"read_id":41});
        let mut missing=off.clone();missing.as_object_mut().unwrap().remove("proof_id");
        let mut wrong=on.clone();wrong["read_id"]=json!(42);
        let mut duplicate=on.clone();duplicate["items"][1]=duplicate["items"][0].clone();
        for (body,valid) in [(off.to_string(),true),(on.to_string(),true),(missing.to_string(),false),(wrong.to_string(),false),(duplicate.to_string(),false),(off.to_string().replace("\"proof_id\":null","\"proof_id\":null,\"proof_\\u0069d\":null"),false)] {
            let builder=PluginBuilder::new().method("chats.preview_pinned_order",move|_:Call<ch_protocol::methods::ChatsPreviewPinnedOrderParams>| {
                let raw=serde_json::value::RawValue::from_string(body.clone()).unwrap();async move {Ok(raw)}
            });
            assert_eq!(builder.handlers["chats.preview_pinned_order"](call("chats.preview_pinned_order",json!({"account_id":"synthetic","folder_id":null}),41)).await.is_ok(),valid);
        }
    }
}

#[cfg(test)]
mod folder_rules_wire_tests {
    use super::*;
    use crate::transport::Out;
    use serde_json::json;
    fn params()->Value {json!({"account_id":"synthetic","folder_id":"2","rules":{"exclude_read":false},"review":{"proof_id":"a".repeat(64),"read_id":41}})}
    fn call(method:&str,params:Value,id:i64)->Call<Value> {
        let (tx,_rx)=mpsc::unbounded_channel();
        let host=Host(Arc::new(Shared::new(tx,Default::default())));
        Call {params,id:RequestId::Number(id),method:method.into(),host,account:None,token:CancellationToken::new(),reset:Arc::new(Notify::new())}
    }
    fn caps()->Capabilities {
        let mut caps=Capabilities::new();for key in ["folders","folders.matching","folders.rules.preview"] {caps.enable(key);}
        caps.enable_with("folders.rules",&json!({"review_profile":1,"fields":ch_protocol::folder_rules::FIELDS}));caps
    }
    async fn frame(rx:&mut mpsc::UnboundedReceiver<Out>)->Value {
        match rx.recv().await.unwrap() {Out::Frame(bytes)=>serde_json::from_slice(&bytes).unwrap(),Out::Close(_)=>panic!("unexpected close")}
    }
    #[tokio::test]
    async fn actual_frame_path_checks_every_original_ancestor_before_map_collapse() {
        let (tx,mut rx)=mpsc::unbounded_channel();let def=Arc::new(PluginBuilder::new());
        let ctx=Arc::new(Ctx {host:Host(Arc::new(Shared::new(tx,def.caps.clone()))),def,tasks:Tasks::default()});
        let mut initialized=true;let mut done=None;
        let raw=json!({"jsonrpc":"2.0","id":42,"method":"folders.set_rules","params":params()}).to_string();
        for bad in [raw.replace("\"params\":","\"params\":{},\"params\":"),raw.replace("\"method\":","\"method\":\"ping\",\"method\":"),raw.replace("\"review\":","\"review\":null,\"review\":"),raw.replace("\"read_id\":41","\"read_id\":4.1e1"),raw.replace("\"id\":42","\"id\":true"),raw.replace("\"read_id\":41","\"read_id\":41,\"read_\\u0069d\":41")] {
            assert_ne!(bad,raw);ctx.handle_frame(bad.as_bytes(),&mut initialized,&mut done);
            assert_eq!(frame(&mut rx).await["error"]["data"]["code"],"INVALID_PARAMS");
        }
        let read=json!({"jsonrpc":"2.0","id":41,"method":"folders.preview_rules","params":{"account_id":"synthetic","folder_id":"2"}}).to_string();
        for bad in [read.replace("\"params\":","\"params\":{},\"params\":"),read.replace("\"folder_id\":\"2\"","\"folder_id\":null"),read.replace("\"id\":41","\"id\":9223372036854775808")] {
            assert_ne!(bad,read);ctx.handle_frame(bad.as_bytes(),&mut initialized,&mut done);
            assert_eq!(frame(&mut rx).await["error"]["data"]["code"],"INVALID_PARAMS");
        }
        assert!(crate::transport::check_folder_rules_frame(br#"{"jsonrpc":"2.0","id":"legacy","method":"folders.set_rules","params":{"account_id":"a","folder_id":"local:old","rules":{"future":1,"future":2}}}"#).is_ok());
    }
    #[tokio::test]
    async fn actual_registered_final_handler_checks_ack_before_empty_and_preserves_no_review_defaults() {
        let ack=json!({"folder_rules":{"version":1,"proof_id":"a".repeat(64),"read_id":41}}).to_string();
        for (index,body) in [ack.clone(),"{}".into(),"null".into(),r#"{"folder_rules":null}"#.into(),ack.replace("\"read_id\":41","\"read_id\":42"),ack.replace("\"folder_rules\":","\"folder_rules\":null,\"folder_rules\":"),ack.replace("\"read_id\":41","\"read_id\":41,\"read_\\u0069d\":41")].into_iter().enumerate() {
            let builder=PluginBuilder::new().method("folders.set_rules",move|_:Call<Value>|{let raw=serde_json::value::RawValue::from_string(body.clone()).unwrap();async move {Ok(raw)}});
            assert_eq!(builder.handlers["folders.set_rules"](call("folders.set_rules",params(),42)).await.is_ok(),index==0,"reviewed ACK case {index}");
        }
        let legacy=json!({"account_id":"synthetic","folder_id":"local:old","rules":{"include_kinds":null,"exclude_chat_ids":null,"pinned_chat_ids":null,"future":true},"future":true});
        let typed=PluginBuilder::new().method("folders.set_rules",|_:Call<ch_protocol::methods::FoldersSetRulesParams>|async{Ok(ch_protocol::methods::FoldersSetRulesResult::default())});
        assert_eq!(typed.handlers["folders.set_rules"](call("folders.set_rules",legacy.clone(),42)).await.unwrap(),json!({}));
        for (body,expected) in [("null",Some(json!({}))),("{}",Some(json!({}))),(r#"{"folder_rules":null}"#,Some(json!({"folder_rules":null}))),(r#"{"folder_rules":{}}"#,None),(r#"{"folder_rules":null,"folder_\u0072ules":null}"#,None)] {
            let raw=PluginBuilder::new().method("folders.set_rules",move|_:Call<Value>|{let raw=serde_json::value::RawValue::from_string(body.into()).unwrap();async move {Ok(raw)}});
            let result=raw.handlers["folders.set_rules"](call("folders.set_rules",legacy.clone(),42)).await;
            if let Some(expected)=expected {assert_eq!(result.unwrap(),expected);} else {assert!(result.is_err());}
        }
        let bare=PluginBuilder::new().method("folders.set_rules",|_:Call<Value>|async{Ok(ch_protocol::methods::FoldersSetRulesResult::default())});
        assert!(bare.handlers["folders.set_rules"](call("folders.set_rules",params(),42)).await.is_err());
    }
    #[tokio::test]
    async fn actual_preview_handler_checks_counts_nulls_selector_and_original_read_id() {
        let off=json!({"version":1,"can_edit":false,"folder":null,"proof_id":null,"read_id":null});
        let on=json!({"version":1,"can_edit":true,"folder":{"folder_id":"2","title":"Synthetic folder","rules":{"include_kinds":["contacts","channels"],"exclude_muted":false,"exclude_read":true,"exclude_archived":false},"reference_counts":{"included":0,"pinned":1,"excluded":4096}},"proof_id":"a".repeat(64),"read_id":41});
        let mut missing=off.clone();missing.as_object_mut().unwrap().remove("folder");
        let mut wrong_id=on.clone();wrong_id["read_id"]=json!(42);
        let mut wrong_folder=on.clone();wrong_folder["folder"]["folder_id"]=json!("3");
        let mut no_counts=on.clone();no_counts["folder"].as_object_mut().unwrap().remove("reference_counts");
        let mut false_folder=off.clone();false_folder["folder"]=on["folder"].clone();
        let mut bool_count=on.clone();bool_count["folder"]["reference_counts"]["included"]=json!(true);
        for (body,valid) in [(off.to_string(),true),(on.to_string(),true),(missing.to_string(),false),(wrong_id.to_string(),false),(wrong_folder.to_string(),false),(no_counts.to_string(),false),(false_folder.to_string(),false),(bool_count.to_string(),false),(on.to_string().replace("\"reference_counts\":","\"reference_counts\":null,\"reference_counts\":"),false)] {
            let builder=PluginBuilder::new().method("folders.preview_rules",move|_:Call<ch_protocol::methods::FoldersPreviewRulesParams>|{let raw=serde_json::value::RawValue::from_string(body.clone()).unwrap();async move {Ok(raw)}});
            assert_eq!(builder.handlers["folders.preview_rules"](call("folders.preview_rules",json!({"account_id":"synthetic","folder_id":"2"}),41)).await.is_ok(),valid);
        }
    }
    #[tokio::test]
    async fn actual_dispatch_requires_original_version_exact_caps_and_both_handlers() {
        for (api,capabilities,with_final,valid_support) in [
            ("1.15.0",caps(),true,true),("1.14.0",caps(),true,false),("01.15.0",caps(),true,false),
            ("1.15.0",Capabilities::new(),true,false),("1.15.0",caps(),false,false),
        ] {
            let (tx,mut rx)=mpsc::unbounded_channel();
            let mut def=PluginBuilder::new().method("folders.preview_rules",|_:Call<Value>|async{Ok(json!({"version":1,"can_edit":false,"folder":null,"proof_id":null,"read_id":null}))});
            if with_final {def=def.method("folders.set_rules",|_:Call<Value>|async{Ok(json!({}))});}
            def.caps=capabilities;
            let def=Arc::new(def);let host=Host(Arc::new(Shared::new(tx,def.caps.clone())));
            let ctx=Arc::new(Ctx {def,host,tasks:Tasks::default()});
            ctx.initialize(json!({"api_version":api,"core_version":"synthetic","plugin_dir":"/synthetic/missing","locale":"en-US","log_level":"error"})).unwrap();
            // No account exists: supported syntax reaches the original account gate;
            // unavailable/older declarations refuse before any handler can run.
            ctx.call(RequestId::Number(41),"folders.preview_rules".into(),json!({"account_id":"synthetic","folder_id":"2"}));
            assert_eq!(frame(&mut rx).await["error"]["data"]["code"],if valid_support {"UNKNOWN_ACCOUNT"} else {"NOT_SUPPORTED"});
        }
    }
}

#[cfg(test)]
#[path = "sign_out_wire_tests.rs"]
mod sign_out_wire_tests;
