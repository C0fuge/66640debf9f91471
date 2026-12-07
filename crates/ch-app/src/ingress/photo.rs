//! Photo selections are session receipts, separate from message FileStage/outbox.
use super::*;
use crate::chat_flags::group_metadata::Original;
use ch_core::{
    host::PhotoOrigin,
    managed_stage::{
        CopyDescription,
        manifest::{Manifest, Scope},
    },
};

pub(crate) struct Entry {
    pub original: Original,
    pub origin: Option<Arc<PhotoOrigin>>,
    pub manifest: Option<Manifest>,
    state: &'static str,
    error: Option<&'static str>,
    active: Option<CancellationToken>,
    busy: bool,
}
impl Entry {
    fn render(&self, id: &str) -> Value {
        let m = self.manifest.as_ref();
        let image = m.and_then(|m| m.image.as_ref());
        json!({"selection":id,"thread":self.original.target.thread,"state":self.state,
            "name":m.map(|m|&m.name),"size":m.map(|m|m.size),"width":image.map(|i|i.width),
            "height":image.map(|i|i.height),"error":self.error})
    }
}
fn key(k: &str) -> bool {
    !k.is_empty()
        && k.len() <= 128
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
fn scope(t: &Thread) -> Result<()> {
    if !valid_thread(t) || t.topic_id.is_some() || t.chat_id.starts_with("local:") {
        Err(Failure::Invalid)
    } else {
        Ok(())
    }
}
fn check(s: &Service, e: &Entry, t: &Thread) -> Result<()> {
    scope(t)?;
    if &e.original.target.thread != t {
        return Err(Failure::Missing);
    }
    e.original.live(&s.core)?;
    e.original.target.exists(&lock(&s.db))
}
fn fs_error(_: fs::Error) -> Failure {
    Failure::Conflict
}
/// Canonical bounded byte transport; no paths or descriptors cross the bridge.
fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let a = c[0] as usize;
        let b = *c.get(1).unwrap_or(&0) as usize;
        let d = *c.get(2).unwrap_or(&0) as usize;
        out.push(TABLE[a >> 2] as char);
        out.push(TABLE[((a & 3) << 4) | (b >> 4)] as char);
        out.push(if c.len() > 1 {
            TABLE[((b & 15) << 2) | (d >> 6)] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            TABLE[d & 63] as char
        } else {
            '='
        });
    }
    out
}
impl Service {
    #[cfg(test)]
    pub(crate) fn fill_photo_request_keys_for_test(&self) {
        let mut l = lock(&self.ledger);
        let count = KEYS - l.photo_keys.len();
        for n in 0..count {
            l.keys.insert(format!("old-{n}"), u64::MAX);
        }
    }
    #[cfg(test)]
    pub(crate) fn get_photo_sync_for_test(&self, t: &Thread, key: &str) -> Option<String> {
        let l = lock(&self.ledger);
        let e = l.photos.get(l.photo_keys.get(key)?)?;
        (&e.original.target.thread == t).then(|| e.state.to_owned())
    }

    pub(crate) async fn get_photo(&self, t: Thread, k: String) -> Result<Value> {
        scope(&t)?;
        if !key(&k) {
            return Err(Failure::Invalid);
        }
        let l = lock(&self.ledger);
        if l.closed {
            return Err(Failure::Unavailable);
        }
        let Some(id) = l.photo_keys.get(&k) else {
            return Ok(Value::Null);
        };
        let e = l.photos.get(id).ok_or(Failure::Missing)?;
        check(self, e, &t)?;
        Ok(e.render(id))
    }
    pub(crate) async fn start_photo(
        self: &Arc<Self>,
        original: Original,
        origin: PhotoOrigin,
        k: String,
    ) -> Result<Value> {
        let t = original.target.thread.clone();
        scope(&t)?;
        if !key(&k) {
            return Err(Failure::Invalid);
        }
        let _start = self.starts.try_lock().map_err(|_| Failure::Conflict)?;
        // Receipt first, including uncertainty; never reopen on a repeated key.
        let existing = { lock(&self.ledger).photo_keys.get(&k).cloned() };
        if let Some(id) = existing {
            let l = lock(&self.ledger);
            let e = l.photos.get(&id).ok_or(Failure::Missing)?;
            check(self, e, &t)?;
            return Ok(e.render(&id));
        }
        let provider = lock(&self.provider).clone().ok_or(Failure::Unsupported)?;
        original.live(&self.core)?;
        original.target.exists(&lock(&self.db))?;
        let id = token().map_err(|_| Failure::Internal)?;
        let cancel = self.stop.child_token();
        let mut l = lock(&self.ledger);
        l.capacity()?;
        if l.keys.contains_key(&k)
            || l.keys.len() + l.photo_keys.len() >= KEYS
            || l.photos
                .values()
                .filter(|e| !matches!(e.state, "cancelled" | "failed"))
                .count()
                >= 16
            || l.photos.contains_key(&id)
            || l.ids.contains_key(&id)
            || l.unsettled_charge
        {
            return Err(Failure::Conflict);
        }
        l.photo_keys.insert(k, id.clone());
        l.photos.insert(
            id.clone(),
            Entry {
                original: original.clone(),
                origin: Some(Arc::new(origin)),
                manifest: None,
                state: "choosing",
                error: None,
                active: Some(cancel.clone()),
                busy: false,
            },
        );
        let result = l.photos[&id].render(&id);
        let s = self.clone();
        let selected = id.clone();
        l.tasks.push(tokio::spawn(async move {
            let result = s.choose_photo(&selected, &original, provider, cancel).await;
            let mut l = lock(&s.ledger);
            if let Some(e) = l.photos.get_mut(&selected) {
                e.active = None;
                match result {
                    Ok(Some(m)) => {
                        e.manifest = Some(m);
                        e.state = "ready";
                    }
                    Ok(None) => {
                        e.state = "cancelled";
                        e.origin = None;
                    }
                    Err(code) => {
                        e.state = "failed";
                        e.error = Some(code);
                        e.origin = None;
                    }
                }
            }
            l.dirty.insert(t.account_id);
        }));
        Ok(result)
    }
    async fn choose_photo(
        self: &Arc<Self>,
        id: &str,
        original: &Original,
        provider: Arc<dyn OpenFileDialog>,
        cancel: CancellationToken,
    ) -> std::result::Result<Option<Manifest>, &'static str> {
        // No storage binding/lease or group/settings guard crosses the human chooser.
        let valid = || {
            original.live(&self.core).is_ok() && !cancel.is_cancelled() && !self.stop.is_cancelled()
        };
        if !valid() {
            return Err("owner_changed");
        }
        let (send, receive) = tokio::sync::oneshot::channel();
        provider.choose_open(Box::new(move |result| {
            let _ = send.send(result);
        }));
        let answer = tokio::select! {biased;
            _=cancel.cancelled()=>return Ok(None),
            _=original.target.run.cancelled()=>return Err("owner_changed"),
            value=receive=>value,
        };
        if !valid() {
            return Err("owner_changed");
        }
        let path = match answer {
            Ok(Ok(Some(path))) => path,
            Ok(Ok(None)) => return Ok(None),
            _ => return Err("chooser_uncertain"),
        };
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&original.target.original)
            .await
            .map_err(|_| "owner_changed")?;
        if !valid() {
            return Err("owner_changed");
        }
        original
            .target
            .exists(&lock(&self.db))
            .map_err(|_| "owner_changed")?;
        let slot = self
            .scan
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| "unavailable")?;
        if !valid() {
            return Err("owner_changed");
        }
        let roots = self.private_roots();
        let reader = self
            .core
            .stage_mutations()
            .read_scope()
            .map_err(|_| "storage")?;
        let s = self.clone();
        let o = original.clone();
        let worker_cancel = cancel.clone();
        let source = blocking(move || {
            o.live(&s.core)?;
            o.target.exists(&lock(&s.db))?;
            if worker_cancel.is_cancelled() {
                return Err(Failure::Unavailable);
            }
            fs::Source::open_counted(&path, &roots, 1_048_576, reader).map_err(fs_error)
        })
        .await
        .map_err(|_| "unsafe_source")?;
        if !valid() {
            return Err("owner_changed");
        }
        let size = source.len();
        let name = source.display_name().to_owned();
        {
            let mut l = lock(&self.ledger);
            let e = l.photos.get_mut(id).ok_or("owner_changed")?;
            check(self, e, &original.target.thread).map_err(|_| "owner_changed")?;
            e.state = "copying";
        }
        let target = &original.target;
        let description = CopyDescription {
            stage_id: id.into(),
            scope: Scope {
                account: target.owner.account_id.clone(),
                plugin: target.owner.plugin_id.clone(),
                account_created: target.owner.created_at,
                chat: target.thread.chat_id.clone(),
                topic: None,
            },
            created: ch_db::now_millis(),
            name,
            size,
            limit: 1_048_576,
            mp4_video: false,
        };
        let s = self.clone();
        let o = original.clone();
        let copy_cancel = cancel.clone();
        let m = self
            .core
            .stage_publisher()
            .copy_group_photo(binding, description, source, move |_| {
                let _slot = &slot;
                if copy_cancel.is_cancelled()
                    || s.stop.is_cancelled()
                    || o.live(&s.core).is_err()
                    || o.target.exists(&lock(&s.db)).is_err()
                {
                    return Err(fs::Error::TargetChanged);
                }
                Ok(())
            })
            .await
            .map_err(|e| {
                if e == fs::Error::Unknown {
                    lock(&self.ledger).unsettled_charge = true;
                }
                match e {
                    fs::Error::Busy => "capacity",
                    fs::Error::TooLarge => "too_large",
                    fs::Error::TargetChanged | fs::Error::Cancelled => "owner_changed",
                    fs::Error::Storage | fs::Error::Unknown => "storage",
                    _ => "invalid_image",
                }
            })?;
        if !valid() {
            return Err("owner_changed");
        }
        original
            .target
            .exists(&lock(&self.db))
            .map_err(|_| "owner_changed")?;
        self.inventory_changed();
        Ok(Some(m))
    }
    pub(crate) async fn cancel_photo(&self, t: Thread, id: String) -> Result<Value> {
        scope(&t)?;
        if !valid_id(&id) {
            return Err(Failure::Invalid);
        }
        let mut l = lock(&self.ledger);
        let e = l.photos.get_mut(&id).ok_or(Failure::Missing)?;
        check(self, e, &t)?;
        match e.state {
            "choosing" | "copying" => {
                if let Some(c) = &e.active {
                    c.cancel();
                }
            }
            "claimed" | "consumed" => return Err(Failure::Conflict),
            _ => {}
        }
        Ok(e.render(&id))
    }
    pub(crate) fn photo_original(&self, t: &Thread, id: &str) -> Result<Original> {
        if !valid_id(id) {
            return Err(Failure::Invalid);
        }
        let l = lock(&self.ledger);
        let e = l.photos.get(id).ok_or(Failure::Missing)?;
        check(self, e, t)?;
        if e.state != "ready" || e.busy {
            return Err(Failure::Conflict);
        }
        Ok(e.original.clone())
    }
    pub(crate) fn take_photo(
        &self,
        t: &Thread,
        id: &str,
    ) -> Result<(Original, Arc<PhotoOrigin>, Manifest)> {
        let mut l = lock(&self.ledger);
        let e = l.photos.get_mut(id).ok_or(Failure::Missing)?;
        check(self, e, t)?;
        if e.state != "ready" || e.busy {
            return Err(Failure::Conflict);
        }
        let m = e.manifest.clone().ok_or(Failure::Conflict)?;
        let origin = e.origin.clone().ok_or(Failure::Conflict)?;
        e.busy = true;
        Ok((e.original.clone(), origin, m))
    }
    pub(crate) async fn verify_photo(
        &self,
        original: &Original,
        selection: &str,
        deadline: std::time::Instant,
        cancel: &CancellationToken,
    ) -> Result<ch_core::managed_stage::VerifiedPhotoStage> {
        let check = || -> Result<()> {
            original.live(&self.core)?;
            original.target.exists(&lock(&self.db))?;
            if cancel.is_cancelled() || deadline <= std::time::Instant::now() {
                return Err(Failure::Unavailable);
            }
            Ok(())
        };
        check()?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&original.target.original)
            .await?;
        check()?;
        let _scan = tokio::select! {biased;_=cancel.cancelled()=>return Err(Failure::Unavailable),_=tokio::time::sleep(deadline.saturating_duration_since(std::time::Instant::now()))=>return Err(Failure::Unavailable),slot=self.scan.clone().acquire_owned()=>slot.map_err(|_|Failure::Unavailable)?};
        check()?;
        let ready = self
            .core
            .stage_publisher()
            .verify_group_photo_ready(binding, selection.into())
            .await
            .map_err(fs_error)?;
        check()?;
        Ok(ready)
    }
    pub(crate) fn claim_photo_selection(&self, t: &Thread, id: &str) -> Result<()> {
        let mut l = lock(&self.ledger);
        let e = l.photos.get_mut(id).ok_or(Failure::Missing)?;
        check(self, e, t)?;
        if e.busy || e.state != "ready" {
            return Err(Failure::Conflict);
        }
        e.state = "claimed";
        e.origin = None;
        Ok(())
    }
    pub(crate) fn photo_state(&self, id: &str, state: &'static str) {
        let mut l = lock(&self.ledger);
        if let Some(e) = l.photos.get_mut(id) {
            e.busy = false;
            e.state = state;
        }
    }
    pub(crate) async fn read_photo(
        self: &Arc<Self>,
        t: Thread,
        id: String,
        offset: u64,
        length: usize,
    ) -> Result<Value> {
        let original = self.photo_original(&t, &id)?;
        if length == 0 || length > 65536 {
            return Err(Failure::Invalid);
        }
        let (total, manifest) = {
            let mut l = lock(&self.ledger);
            let e = l.photos.get_mut(&id).ok_or(Failure::Missing)?;
            check(self, e, &t)?;
            if e.busy {
                return Err(Failure::Conflict);
            }
            let total = e.manifest.as_ref().ok_or(Failure::Conflict)?.size;
            if offset.checked_add(length as u64).is_none_or(|n| n > total) {
                return Err(Failure::Invalid);
            }
            e.busy = true;
            (total, e.manifest.clone().ok_or(Failure::Conflict)?)
        };
        let s = self.clone();
        let selected = id.clone();
        let (send, receive) = tokio::sync::oneshot::channel();
        {
            let mut l = lock(&self.ledger);
            if let Err(e) = l.capacity() {
                l.photos.get_mut(&id).ok_or(Failure::Missing)?.busy = false;
                return Err(e);
            }
            l.tasks.push(tokio::spawn(async move {
            let result=async {
                let binding=s.core.accounts().storage_binding_for_observation(&original.target.original).await?;
                original.live(&s.core)?;original.target.exists(&lock(&s.db))?;
                let _scan=s.scan.clone().acquire_owned().await.map_err(|_|Failure::Unavailable)?;
                original.live(&s.core)?;
                let ready=s.core.stage_publisher().verify_group_photo_ready(binding,selected.clone()).await.map_err(fs_error)?;
                original.live(&s.core)?;original.target.exists(&lock(&s.db))?;
                if ready.manifest()!=&manifest {return Err(Failure::Conflict);}
                let (_ready,bytes)=s.core.stage_publisher().read_group_photo_range(ready,offset,length).await.map_err(fs_error)?;
                original.live(&s.core)?;original.target.exists(&lock(&s.db))?;
                Ok(json!({"selection":selected,"offset":offset,"total":total,"bytesBase64":base64(&bytes),"eof":offset+length as u64==total}))
            }.await;
            if let Some(e)=lock(&s.ledger).photos.get_mut(&selected) {e.busy=false;}
            let _=send.send(result);
        }));
        }
        receive.await.map_err(|_| Failure::Unavailable)?
    }
    pub(crate) async fn discard_photo(self: &Arc<Self>, t: Thread, id: String) -> Result<Value> {
        let original = self.photo_original(&t, &id)?;
        let manifest = {
            let mut l = lock(&self.ledger);
            let e = l.photos.get_mut(&id).ok_or(Failure::Missing)?;
            check(self, e, &t)?;
            if e.origin.is_none() || e.busy {
                return Err(Failure::Conflict);
            }
            e.busy = true;
            e.manifest.clone().ok_or(Failure::Conflict)?
        };
        let s = self.clone();
        let selected = id.clone();
        let (send, receive) = tokio::sync::oneshot::channel();
        {
            let mut l = lock(&self.ledger);
            if let Err(e) = l.capacity() {
                l.photos.get_mut(&id).ok_or(Failure::Missing)?.busy = false;
                return Err(e);
            }
            l.tasks.push(tokio::spawn(async move {
                let result = async {
                    let binding = s
                        .core
                        .accounts()
                        .storage_binding_for_observation(&original.target.original)
                        .await?;
                    original.live(&s.core)?;
                    original.target.exists(&lock(&s.db))?;
                    let _scan = s
                        .scan
                        .clone()
                        .acquire_owned()
                        .await
                        .map_err(|_| Failure::Unavailable)?;
                    let path = s
                        .core
                        .host()
                        .config()
                        .upload_dir(&original.target.owner.account_id)
                        .join(&selected)
                        .join("bytes");
                    let result = s
                        .core
                        .stage_publisher()
                        .discard_ready(&binding, manifest.clone())
                        .await
                        .map_err(fs_error)?;
                    original.live(&s.core)?;
                    original.target.exists(&lock(&s.db))?;
                    match result {
                        ch_core::managed_stage::ReadyDiscard::Fresh(closed) => closed
                            .validate_original(&binding, &manifest, &path)
                            .map_err(fs_error)?,
                        _ => return Err(Failure::Conflict),
                    }
                    let mut l = lock(&s.ledger);
                    let e = l.photos.get_mut(&selected).ok_or(Failure::Missing)?;
                    check(&s, e, &t)?;
                    e.busy = false;
                    e.origin = None;
                    e.state = "cancelled";
                    Ok(e.render(&selected))
                }
                .await;
                if let Some(e) = lock(&s.ledger).photos.get_mut(&selected) {
                    e.busy = false;
                }
                s.inventory_changed();
                let _ = send.send(result);
            }));
        }
        receive.await.map_err(|_| Failure::Unavailable)?
    }
}
