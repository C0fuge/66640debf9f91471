//! A local attachment gesture grants one file inspection for the mounted composer.
use crate::{
    App,
    ingress::DropAuthority,
    wire::{Failure, Thread},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

const MAX_FILES: usize = 10;
const MAX_POINT: f64 = 32768.0;
const DROP_LIFETIME: Duration = Duration::from_secs(30);
const PASTE_READ_LIFETIME: Duration = Duration::from_secs(3);
const MAX_SEQUENCE: u64 = (1 << 53) - 1;

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeDropBounds {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}
impl NativeDropBounds {
    fn valid(self) -> bool {
        [self.left, self.top, self.right, self.bottom]
            .into_iter()
            .all(|v| (0.0..=MAX_POINT).contains(&v))
            && self.left < self.right
            && self.top < self.bottom
    }
    fn contains(self, x: f64, y: f64) -> bool {
        self.left <= x && x < self.right && self.top <= y && y < self.bottom
    }
}

/// The renderer receives no filesystem information from the app's drop adapter.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeDropNotice {
    view_id: String,
    drop_id: String,
    batch_id: String,
    index: usize,
    total: usize,
    #[serde(flatten)]
    gesture: NativeGesture,
}

#[derive(Clone, Serialize)]
#[serde(untagged)]
enum NativeGesture {
    Drop {
        x: f64,
        y: f64,
    },
    Paste {
        #[serde(rename = "pasteFocusId")]
        focus: String,
        #[serde(flatten, skip_serializing_if = "Option::is_none")]
        point: Option<NativePastePoint>,
    },
}
impl NativeGesture {
    fn within(&self, bounds: NativeDropBounds) -> bool {
        match self {
            Self::Drop { x, y } => bounds.contains(*x, *y),
            Self::Paste { .. } => true,
        }
    }
}

struct PasteFocus {
    id: String,
    life: CancellationToken,
    bounds: Option<NativeDropBounds>,
}
impl PasteFocus {
    fn contains(&self, point: Option<NativePastePoint>) -> bool {
        point.is_none_or(|at| {
            self.bounds
                .is_some_and(|bounds| bounds.contains(at.x, at.y))
        })
    }
}

#[derive(Clone, Copy, Serialize)]
pub struct NativePastePoint {
    pub x: f64,
    pub y: f64,
}

/// A native menu or keyboard gesture retains its original focus and clipboard owner.
pub struct NativePasteContext {
    focus: String,
    authority: Arc<DropAuthority>,
    point: Option<NativePastePoint>,
}
impl NativePasteContext {
    pub fn live(&self) -> bool {
        self.authority.live()
    }
}

/// A clipboard read may start only after the actual native paste action.
pub struct NativePasteActivation {
    context: NativePasteContext,
    expires: Instant,
}
impl NativePasteActivation {
    pub fn live(&self) -> bool {
        self.context.live() && Instant::now() < self.expires
    }
}

#[derive(PartialEq, Eq)]
struct Scope {
    document: String,
    thread: Thread,
    session: String,
    view: String,
}
struct Armed {
    scope: Scope,
    bounds: NativeDropBounds,
    life: CancellationToken,
    authority: Option<Arc<DropAuthority>>,
    paste_focus: Option<PasteFocus>,
}
struct CapturedBatch {
    id: String,
    files: VecDeque<(String, PathBuf)>,
    offer_expires_at: Option<Instant>,
    gesture: NativeGesture,
    paste_authority: Option<Arc<DropAuthority>>,
}
impl CapturedBatch {
    fn take(&mut self, id: &str) -> Option<PathBuf> {
        if self.files.front().is_none_or(|(next, _)| next != id) {
            return None;
        }
        let (_, path) = self.files.pop_front()?;
        // Accepting one original member claims the exact batch for this view.
        // Its siblings can wait for the real file scanner without expiring
        // while the first member is still being copied.
        self.offer_expires_at = None;
        Some(path)
    }
}
#[derive(Default)]
struct State {
    document: Option<String>,
    sequence: u64,
    paste_sequence: u64,
    armed: Option<Armed>,
    dragging: bool,
    pending: Option<CapturedBatch>,
}
impl State {
    fn clear(&mut self) {
        if let Some(armed) = self.armed.take() {
            armed.life.cancel();
        }
        self.dragging = false;
        self.pending = None;
    }
    fn prune(&mut self, now: Instant) {
        if self.pending.as_ref().is_some_and(|batch| {
            batch.offer_expires_at.is_some_and(|expires| expires <= now)
                || batch
                    .paste_authority
                    .as_ref()
                    .is_some_and(|authority| !authority.live())
        }) {
            self.pending = None;
        }
        if self
            .armed
            .as_ref()
            .and_then(|a| a.authority.as_ref())
            .is_some_and(|a| !a.live())
        {
            self.clear();
        }
    }
}
#[derive(Default)]
pub(crate) struct NativeDrops(Mutex<State>);
impl NativeDrops {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(crate) fn clear(&self, new_document: bool) {
        let mut state = self.state();
        state.clear();
        if new_document {
            state.document = None;
            state.sequence = 0;
            state.paste_sequence = 0;
        }
    }
    fn disarm(&self, document: &str, view: &str, sequence: u64) -> bool {
        let mut state = self.state();
        if state.document.as_deref() != Some(document)
            || sequence <= state.sequence
            || sequence > MAX_SEQUENCE
        {
            return false;
        }
        // A disarm can reach the dispatcher before its earlier async arm.
        state.sequence = sequence;
        if !state
            .armed
            .as_ref()
            .is_some_and(|armed| armed.scope.view == view)
        {
            return false;
        }
        state.clear();
        true
    }
    fn enter(&self) {
        let mut state = self.state();
        state.prune(Instant::now());
        state.dragging = state
            .armed
            .as_ref()
            .is_some_and(|armed| armed.authority.is_some());
    }
    fn capture(&self, paths: &[PathBuf], x: f64, y: f64, now: Instant) -> Vec<NativeDropNotice> {
        let mut state = self.state();
        state.prune(now);
        if !std::mem::take(&mut state.dragging) {
            return vec![];
        }
        let Some(armed) = &state.armed else {
            return vec![];
        };
        let gesture = NativeGesture::Drop { x, y };
        if !gesture.within(armed.bounds) {
            return vec![];
        }
        Self::offer(&mut state, paths, gesture, None, now)
    }
    fn offer(
        state: &mut State,
        paths: &[PathBuf],
        gesture: NativeGesture,
        paste_authority: Option<Arc<DropAuthority>>,
        now: Instant,
    ) -> Vec<NativeDropNotice> {
        let Some(armed) = &state.armed else {
            return vec![];
        };
        if paths.is_empty()
            || paths.len() > MAX_FILES
            || paths
                .iter()
                .any(|path| !path.is_absolute() || path.as_os_str().as_encoded_bytes().len() > 4096)
        {
            return vec![];
        }
        let view = armed.scope.view.clone();
        let Ok(batch_id) = crate::ingress::token() else {
            return vec![];
        };
        if state
            .pending
            .as_ref()
            .is_some_and(|batch| batch.id == batch_id || batch.offer_expires_at.is_none())
        {
            return vec![];
        }
        let mut files = VecDeque::with_capacity(paths.len());
        let mut notices = Vec::with_capacity(paths.len());
        for (index, path) in paths.iter().enumerate() {
            let Ok(drop_id) = crate::ingress::token() else {
                return vec![];
            };
            if files.iter().any(|(id, _)| id == &drop_id)
                || state
                    .pending
                    .as_ref()
                    .is_some_and(|batch| batch.files.iter().any(|(id, _)| id == &drop_id))
            {
                return vec![];
            }
            files.push_back((drop_id.clone(), path.clone()));
            notices.push(NativeDropNotice {
                view_id: view.clone(),
                drop_id,
                batch_id: batch_id.clone(),
                index,
                total: paths.len(),
                gesture: gesture.clone(),
            });
        }
        state.pending = Some(CapturedBatch {
            id: batch_id,
            files,
            offer_expires_at: Some(now + DROP_LIFETIME),
            gesture,
            paste_authority,
        });
        notices
    }
    fn take(&self, scope: &Scope, id: &str, now: Instant) -> Option<(PathBuf, Arc<DropAuthority>)> {
        let mut state = self.state();
        state.prune(now);
        let armed = state.armed.as_ref().filter(|armed| &armed.scope == scope)?;
        let bounds = armed.bounds;
        let drop_authority = armed.authority.clone()?;
        let batch = state
            .pending
            .as_mut()
            .filter(|batch| batch.offer_expires_at.is_none() || batch.gesture.within(bounds))?;
        let authority = batch.paste_authority.clone().unwrap_or(drop_authority);
        let path = batch.take(id)?;
        if batch.files.is_empty() {
            state.pending = None;
        }
        Some((path, authority))
    }
}

impl App {
    pub fn native_file_drop_document(&self) -> Option<String> {
        if self._demo.is_some() || !self.ingress.available() || self.stop.is_cancelled() {
            return None;
        }
        let mut state = self.native_file_drop.state();
        if state.document.is_none() {
            state.document = Some(crate::ingress::token().ok()?);
        }
        state.document.clone()
    }

    pub async fn arm_native_file_drop(
        &self,
        document: &str,
        thread: Value,
        session: String,
        view: String,
        sequence: u64,
        bounds: NativeDropBounds,
    ) -> bool {
        let Ok(_privacy) = self.app_lock.access().await else {
            return false;
        };
        let Ok(thread) = serde_json::from_value::<Thread>(thread) else {
            return false;
        };
        if self._demo.is_some()
            || !self.ingress.available()
            || self.core.storage_failed()
            || !crate::ingress::valid_id(&view)
            || !crate::ingress::valid_id(&session)
            || !bounds.valid()
            || sequence > MAX_SEQUENCE
        {
            return false;
        }
        let scope = Scope {
            document: document.into(),
            thread: thread.clone(),
            session: session.clone(),
            view,
        };
        let life = {
            let mut state = self.native_file_drop.state();
            state.prune(Instant::now());
            if state.document.as_deref() != Some(document)
                || sequence <= state.sequence
                || self.app_lock.is_locked()
                || self.stop.is_cancelled()
            {
                return false;
            }
            state.sequence = sequence;
            if let Some(armed) = &mut state.armed
                && armed.scope == scope
                && armed.authority.is_some()
            {
                armed.bounds = bounds;
                if state.pending.as_ref().is_some_and(|batch| {
                    batch.offer_expires_at.is_some() && !batch.gesture.within(bounds)
                }) {
                    state.pending = None;
                }
                return true;
            }
            state.clear();
            let life = CancellationToken::new();
            state.armed = Some(Armed {
                scope,
                bounds,
                life: life.clone(),
                authority: None,
                paste_focus: None,
            });
            life
        };
        let Ok(authority) = self.ingress.drop_authority(thread, &session, life).await else {
            return false;
        };
        let mut state = self.native_file_drop.state();
        if state.document.as_deref() != Some(document)
            || !authority.live()
            || self.app_lock.is_locked()
            || self.stop.is_cancelled()
        {
            return false;
        }
        let Some(armed) = &mut state.armed else {
            return false;
        };
        armed.authority = Some(authority);
        true
    }
    pub fn disarm_native_file_drop(&self, document: &str, view: &str, sequence: u64) -> bool {
        crate::ingress::valid_id(view) && self.native_file_drop.disarm(document, view, sequence)
    }
    pub fn set_native_file_paste_focus(
        &self,
        document: &str,
        view: &str,
        sequence: u64,
        focus: Option<String>,
        bounds: Option<NativeDropBounds>,
    ) -> bool {
        let mut state = self.native_file_drop.state();
        if state.document.as_deref() != Some(document)
            || sequence <= state.paste_sequence
            || sequence > MAX_SEQUENCE
            || focus
                .as_deref()
                .is_some_and(|id| !crate::ingress::valid_id(id))
            || bounds.is_some_and(|bounds| !bounds.valid())
        {
            return false;
        }
        state.paste_sequence = sequence;
        let Some(armed) = &mut state.armed else {
            return false;
        };
        if armed.scope.view != view {
            return false;
        }
        if let Some(current) = &mut armed.paste_focus
            && Some(current.id.as_str()) == focus.as_deref()
        {
            current.bounds = bounds;
            return true;
        }
        if let Some(previous) = armed.paste_focus.take() {
            previous.life.cancel();
        }
        if let Some(id) = focus {
            if self.app_lock.is_locked()
                || self.stop.is_cancelled()
                || self.core.storage_failed()
                || !armed
                    .authority
                    .as_ref()
                    .is_some_and(|authority| authority.live())
            {
                return false;
            }
            armed.paste_focus = Some(PasteFocus {
                id,
                life: armed.life.child_token(),
                bounds,
            });
        }
        true
    }
    /// Called only by native handlers, never through an invoke command.
    pub fn native_file_paste_context(
        &self,
        clipboard: CancellationToken,
        point: Option<NativePastePoint>,
    ) -> Option<NativePasteContext> {
        if self.app_lock.is_locked() || self.stop.is_cancelled() || self.core.storage_failed() {
            return None;
        }
        let now = Instant::now();
        let mut state = self.native_file_drop.state();
        state.prune(now);
        let armed = state.armed.as_ref()?;
        let focus = armed.paste_focus.as_ref()?;
        if !focus.contains(point) {
            return None;
        }
        let context = NativePasteContext {
            focus: focus.id.clone(),
            authority: armed
                .authority
                .as_ref()?
                .for_paste(focus.life.child_token(), clipboard),
            point,
        };
        context.live().then_some(context)
    }
    pub fn activate_native_file_paste(
        &self,
        context: NativePasteContext,
    ) -> Option<NativePasteActivation> {
        if !context.live()
            || self.app_lock.is_locked()
            || self.stop.is_cancelled()
            || self.core.storage_failed()
        {
            return None;
        }
        let state = self.native_file_drop.state();
        let focus = state.armed.as_ref()?.paste_focus.as_ref()?;
        if focus.id != context.focus || !focus.contains(context.point) {
            return None;
        }
        Some(NativePasteActivation {
            context,
            expires: Instant::now() + PASTE_READ_LIFETIME,
        })
    }
    /// Complete a single original paste read. No renderer-supplied path is accepted.
    pub fn capture_native_file_paste(
        &self,
        activation: NativePasteActivation,
        paths: &[PathBuf],
    ) -> Vec<NativeDropNotice> {
        let now = Instant::now();
        let mut state = self.native_file_drop.state();
        state.prune(now);
        if !activation.live()
            || self.app_lock.is_locked()
            || self.stop.is_cancelled()
            || self.core.storage_failed()
        {
            return vec![];
        }
        NativeDrops::offer(
            &mut state,
            paths,
            NativeGesture::Paste {
                focus: activation.context.focus,
                point: activation.context.point,
            },
            Some(activation.context.authority),
            now,
        )
    }
    pub fn discard_native_file_drop_batch(&self, document: &str, view: &str, batch: &str) -> bool {
        let mut state = self.native_file_drop.state();
        if !state
            .armed
            .as_ref()
            .is_some_and(|armed| armed.scope.document == document && armed.scope.view == view)
            || !state
                .pending
                .as_ref()
                .is_some_and(|pending| pending.id == batch)
        {
            return false;
        }
        state.pending = None;
        true
    }
    pub fn reset_native_file_drop(&self, new_document: bool) {
        self.native_file_drop.clear(new_document);
    }
    pub fn enter_native_file_drop(&self) {
        if !self.app_lock.is_locked() && !self.stop.is_cancelled() {
            self.native_file_drop.enter();
        }
    }
    pub fn leave_native_file_drop(&self) {
        self.native_file_drop.state().dragging = false;
    }
    /// Desktop framework callback only. Paths never enter an invoke command.
    pub fn capture_native_file_drop(
        &self,
        paths: &[PathBuf],
        x: f64,
        y: f64,
    ) -> Vec<NativeDropNotice> {
        if self.app_lock.is_locked() || self.stop.is_cancelled() || self.core.storage_failed() {
            return vec![];
        }
        self.native_file_drop.capture(paths, x, y, Instant::now())
    }
    pub async fn stage_native_file_drop(
        &self,
        document: &str,
        thread: Value,
        session: String,
        view: String,
        drop_id: String,
        key: String,
    ) -> Value {
        let result = async {
            let _privacy = self.app_lock.access().await?;
            if self.stop.is_cancelled() || self.core.storage_failed() {
                return Err(Failure::Unavailable);
            }
            if !crate::ingress::valid_id(&drop_id) || !crate::ingress::valid_key(&key) {
                return Err(Failure::Invalid);
            }
            let thread = serde_json::from_value::<Thread>(thread).map_err(|_| Failure::Invalid)?;
            let scope = Scope {
                document: document.into(),
                thread: thread.clone(),
                session: session.clone(),
                view,
            };
            let source = self
                .native_file_drop
                .take(&scope, &drop_id, Instant::now())
                .ok_or(Failure::Missing)?;
            self.ingress
                .start_with(thread, session, key, Some(source))
                .await
        }
        .await;
        match result {
            Ok(value) => json!({"ok":true,"value":value}),
            Err(error) => error.reply(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_paste_notice_keeps_its_original_menu_position() {
        let notice = |point| {
            json!(NativeDropNotice {
                view_id: "view".into(),
                drop_id: "file".into(),
                batch_id: "batch".into(),
                index: 0,
                total: 1,
                gesture: NativeGesture::Paste {
                    focus: "editor".into(),
                    point
                },
            })
        };
        let mut keyboard = notice(None);
        assert_eq!(keyboard["pasteFocusId"], "editor");
        assert!(keyboard.get("x").is_none());
        keyboard["x"] = json!(25.0);
        keyboard["y"] = json!(40.0);
        assert_eq!(
            notice(Some(NativePastePoint { x: 25.0, y: 40.0 })),
            keyboard
        );
    }

    #[test]
    fn untouched_batch_expires_but_claimed_batch_can_wait_for_the_original_scan() {
        let now = Instant::now();
        let expires = now + DROP_LIFETIME;
        let batch = || CapturedBatch {
            id: "batch".into(),
            files: VecDeque::from([
                ("a".into(), PathBuf::from("/synthetic/a.txt")),
                ("b".into(), PathBuf::from("/synthetic/b.txt")),
            ]),
            offer_expires_at: Some(expires),
            gesture: NativeGesture::Drop { x: 25.0, y: 40.0 },
            paste_authority: None,
        };
        let mut state = State {
            pending: Some(batch()),
            ..Default::default()
        };
        state.prune(now);
        assert_eq!(state.pending.as_mut().unwrap().take("invalid"), None);
        state.prune(expires);
        assert!(state.pending.is_none());

        let mut claimed = batch();
        assert_eq!(claimed.take("b"), None);
        assert_eq!(claimed.take("a"), Some(PathBuf::from("/synthetic/a.txt")));
        state.pending = Some(claimed);
        state.prune(expires + DROP_LIFETIME);
        let pending = state.pending.as_mut().unwrap();
        assert_eq!(pending.take("a"), None);
        assert_eq!(pending.take("b"), Some(PathBuf::from("/synthetic/b.txt")));
        state.clear();
        assert!(state.pending.is_none());
    }
}
