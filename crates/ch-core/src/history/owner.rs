//! Account generation capture and actual blocking DB-work ownership.
use super::*;
use crate::runtime::RuntimeError;

/// A bounded, owned projection lease. Move it into the actual blocking reader;
/// never retain it across platform/network work. Not a write or filesystem grant.
pub struct HistoryReadLease {
    binding: crate::runtime::AccountStorageBinding,
    _permit: tokio::sync::OwnedSemaphorePermit,
    stop: CancellationToken,
}
impl HistoryReadLease {
    /// Check a page/search/media projection's original durable chat generation
    /// on the actual reader connection, in addition to account ownership.
    pub fn check_generation(&self,conn:&rusqlite::Connection,generation:&ch_db::HistoryGeneration)->Result<()> {
        self.check(conn)?;
        let owner=self.binding.owner();
        if !ch_db::get_conversation_by_id(conn,generation.conversation_id)?
            .is_some_and(|row|row.account_id==owner.account_id) {
            return Err(HistoryError::UnknownAccount(owner.account_id.clone()));
        }
        ch_db::check_history_generation(conn,generation)?;
        Ok(())
    }
    pub fn check(&self, conn: &rusqlite::Connection) -> Result<()> {
        let owner = self.binding.owner();
        if self.stop.is_cancelled() { return Err(HistoryError::UnknownAccount(owner.account_id.clone())); }
        self.binding.observation().check(conn).map_err(|error| runtime(error, &owner.account_id))
    }
}

pub(super) fn runtime(error: RuntimeError, account: &str) -> HistoryError {
    match error {
        RuntimeError::Db(error) => error.into(),
        _ => HistoryError::UnknownAccount(account.to_owned()),
    }
}

impl History {
    /// Refuse new work and revoke unlinearized DB writes. Never abort blocking work.
    pub fn close(&self) {
        *lock(&self.0.closed) = true;
        self.0.stop.cancel();
        self.prune();
    }

    /// Wait for actual DB closures, including ones detached by a dropped caller.
    pub async fn drain(&self) {
        // The semaphore is never closed: an acquire error cannot count as settlement.
        let _settled = self.0.db_slots.clone().acquire_many_owned(DB_JOBS).await
            .expect("history DB semaphore is not closed");
    }

    pub(super) fn active(&self, ctx: &Ctx) -> Result<()> {
        if self.0.stop.is_cancelled() || ctx.owner.is_revoked() {
            return Err(HistoryError::UnknownAccount(ctx.owner.owner().account_id.clone()));
        }
        Ok(())
    }

    pub(super) fn prune(&self) {
        lock(&self.0.chat_locks).retain(|(owner, _), value| !owner.is_revoked() && value.strong_count() > 0);
        lock(&self.0.inflight).retain(|((owner, _), _, _), cell| !owner.is_revoked() && Arc::strong_count(cell) > 1);
        let now = Instant::now();
        lock(&self.0.flood).retain(|(owner, _), until| !owner.is_revoked() && *until > now);
        lock(&self.0.gap_errors).retain(|(owner, _, _), _| !owner.is_revoked());
    }

    pub(super) async fn ctx(&self, ck: &ChatKey) -> Result<Ctx> {
        self.prune();
        if self.0.stop.is_cancelled() { return Err(HistoryError::UnknownAccount(ck.account_id.clone())); }
        // Accounts metadata readers can themselves be blocking. An owned async wrapper
        // keeps their drain permit until actual settlement if the request disappears.
        let permit = self.db_permit()?;
        let accounts = self.0.accounts.clone();
        let id = ck.account_id.clone();
        let owner = tokio::spawn(async move {
            let _permit = permit;
            accounts.storage_observation_for(&id).await.map_err(|error| runtime(error, &id))
        }).await.map_err(|_| worker_failed())??;
        let plugin_id = owner.owner().plugin_id.clone();
        let timestamp_run = (plugin_id == "max" && ck.topic().is_none())
            .then(|| self.0.api.connected_interval(&plugin_id, &ck.account_id)).flatten();
        let mut ctx = Ctx { owner, chat:ck.clone(), generation_captured:false, generation:None, caps:self.0.api.capabilities(&plugin_id), plugin_id, timestamp_run, serial:None };
        ctx.generation=self.capture_generation(&ctx).await?;
        ctx.generation_captured=true;
        self.active(&ctx)?;
        Ok(ctx)
    }

    pub(super) async fn capture_generation(&self,ctx:&Ctx)->Result<Option<ch_db::HistoryGeneration>> {
        let chat=ctx.chat.clone();
        self.read(ctx,move|_,conn| {
            ch_db::conversation_rowid(conn,&chat.account_id,&chat.chat_id)?
                .map(|conv|ch_db::history_generation(conn,conv)).transpose().map_err(Into::into)
        }).await
    }

    fn check_generation(conn:&rusqlite::Connection,ctx:&Ctx)->Result<()> {
        if !ctx.generation_captured {return Ok(());}
        let current=ch_db::conversation_rowid(conn,&ctx.chat.account_id,&ctx.chat.chat_id)?
            .map(|conv|ch_db::history_generation(conn,conv)).transpose()?;
        match (&ctx.generation,current) {
            (Some(original),Some(current)) if *original==current=>Ok(()),
            // A previously uncached chat may be materialized by this original
            // page; any acknowledged clear makes that old admission stale.
            (None,None)=>Ok(()),
            (None,Some(current)) if current.generation==0=>Ok(()),
            _=>Err(ch_db::Error::Invalid("history generation changed".into()).into()),
        }
    }

    pub(super) async fn serial(&self, ctx: &Ctx, ck: &ChatKey) -> Result<Ctx> {
        let mutex = self.chat_lock(ctx, ck);
        let revoked = ctx.owner.revocation();
        let guard = tokio::select! {
            biased;
            _ = self.0.stop.cancelled() => return Err(HistoryError::UnknownAccount(ck.account_id.clone())),
            _ = revoked.cancelled() => return Err(HistoryError::UnknownAccount(ck.account_id.clone())),
            guard = mutex.lock_owned() => guard,
        };
        let mut ctx = ctx.clone();
        ctx.serial = Some(Arc::new(guard));
        self.active(&ctx)?;
        Ok(ctx)
    }

    pub(super) fn chat_lock(&self, ctx: &Ctx, ck: &ChatKey) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = lock(&self.0.chat_locks);
        locks.retain(|(owner, _), value| !owner.is_revoked() && value.strong_count() > 0);
        let scope = (ctx.owner.clone(), ck.clone());
        if let Some(mutex) = locks.get(&scope).and_then(Weak::upgrade) { return mutex; }
        let mutex = Arc::new(tokio::sync::Mutex::new(()));
        locks.insert(scope, Arc::downgrade(&mutex));
        mutex
    }

    pub(super) fn page(&self, ctx: &Ctx, mut page: Page) -> Result<Page> {
        self.active(ctx)?;
        page.owner = Some(ctx.owner.clone());
        if ctx.generation.is_some() {page.generation=ctx.generation.clone();}
        Ok(page)
    }

    /// Extend exact-generation read ownership through a caller's bounded projection.
    pub async fn projection_lease(&self, observed: &AccountStorageObservation) -> Result<HistoryReadLease> {
        if self.0.stop.is_cancelled() || observed.is_revoked() {
            return Err(HistoryError::UnknownAccount(observed.owner().account_id.clone()));
        }
        let permit = self.db_permit()?;
        let accounts = self.0.accounts.clone();
        let observed = observed.clone();
        let stop = self.0.stop.clone();
        tokio::spawn(async move {
            let binding = accounts.storage_binding_for_observation(&observed).await
                .map_err(|error| runtime(error, &observed.owner().account_id))?;
            if stop.is_cancelled() || observed.is_revoked() {
                return Err(HistoryError::UnknownAccount(observed.owner().account_id.clone()));
            }
            Ok(HistoryReadLease { binding, _permit:permit, stop })
        }).await.map_err(|_| worker_failed())?
    }

    fn db_permit(&self) -> Result<tokio::sync::OwnedSemaphorePermit> {
        let closed = lock(&self.0.closed);
        if *closed { return Err(HistoryError::Storage(Arc::new(ch_db::Error::Invalid("history is closed".into())))); }
        self.0.db_slots.clone().try_acquire_owned()
            .map_err(|_| HistoryError::Storage(Arc::new(ch_db::Error::Invalid("history DB work is busy".into()))))
    }

    pub(super) async fn read<T, F>(&self, ctx: &Ctx, f: F) -> Result<T>
    where T:Send+'static, F:FnOnce(&Self, &rusqlite::Connection)->Result<T>+Send+'static {
        self.work(ctx, move |this, ingest, _owner, _stop| f(this, ingest.db().conn())).await
    }

    pub(super) async fn work<T, F>(&self, ctx: &Ctx, f: F) -> Result<T>
    where T:Send+'static, F:FnOnce(&Self, &Ingest, &AccountStorageObservation, &CancellationToken)->Result<T>+Send+'static {
        self.active(ctx)?;
        // Never acquire storage while holding Ingest or an SQLite writer.
        let lease = self.projection_lease(&ctx.owner).await?;
        let this = self.clone();
        let ctx = ctx.clone();
        tokio::task::spawn_blocking(move || {
            let _serial = ctx.serial.clone();
            #[cfg(target_os="linux")]
            let _references=this.0.references.read();
            this.active(&ctx)?;
            let ingest = lock(&this.0.ingest);
            lease.check(ingest.db().conn())?;
            Self::check_generation(ingest.db().conn(),&ctx)?;
            let result = f(&this, &ingest, &ctx.owner, &this.0.stop);
            lease.check(ingest.db().conn())?;
            Self::check_generation(ingest.db().conn(),&ctx)?;
            this.active(&ctx)?;
            result
        }).await.map_err(|_| HistoryError::Storage(Arc::new(ch_db::Error::Invalid("history DB worker failed".into()))))?
    }

    pub(super) async fn global_read<T, F>(&self, f: F) -> Result<T>
    where T:Send+'static, F:FnOnce(&rusqlite::Connection)->Result<T>+Send+'static {
        let permit = self.db_permit()?;
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            #[cfg(target_os="linux")]
            let _references=this.0.references.read();
            if this.0.stop.is_cancelled() {return Err(worker_failed());}
            let ingest = lock(&this.0.ingest);
            f(ingest.db().conn())
        }).await.map_err(|_| HistoryError::Storage(Arc::new(ch_db::Error::Invalid("history DB worker failed".into()))))?
    }
}

fn worker_failed() -> HistoryError {
    HistoryError::Storage(Arc::new(ch_db::Error::Invalid("history DB worker failed".into())))
}
