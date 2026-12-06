//! Original read/review/final App authority in the shared user ledger.
use super::*;
use ch_core::host::{OwnProfileOutcome, OwnProfilePatch, OwnProfileReview, OwnProfileUpdate};
use ch_protocol::profile_update::ProfileUpdateFields;
use serde::Deserialize;

const RECEIPTS: usize = 64;
const DEADLINE: Duration = Duration::from_secs(60);
#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum FirstField {
    Preserve {},
    Set { value: String },
}
#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Field {
    Preserve {},
    Set { value: String },
    Clear {},
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Change {
    first_name: FirstField,
    last_name: Field,
    bio: Field,
}
impl Change {
    fn patch(&self) -> Result<OwnProfilePatch> {
        fn set(value: &str, units: usize, first: bool) -> Result<String> {
            if value.is_empty()
                || value.contains('\0')
                || value.encode_utf16().count() > units
                || first && value.trim().is_empty()
            {
                return Err(Failure::Invalid);
            }
            Ok(value.to_owned())
        }
        fn other(field: &Field, units: usize) -> Result<Option<String>> {
            Ok(match field {
                Field::Preserve {} => None,
                Field::Clear {} => Some(String::new()),
                Field::Set { value } => Some(set(value, units, false)?),
            })
        }
        Ok(OwnProfilePatch {
            first_name: match &self.first_name {
                FirstField::Preserve {} => None,
                FirstField::Set { value } => Some(set(value, 64, true)?),
            },
            last_name: other(&self.last_name, 64)?,
            bio: other(&self.bio, 70)?,
        })
    }
}
fn opaque(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn fields(value: &ProfileUpdateFields) -> Value {
    json!({"firstName":value.first_name,"lastName":value.last_name,"bio":value.bio})
}
#[derive(Clone)]
struct Source {
    original: Original,
    scope: Arc<Scope>,
    caller: CancellationToken,
    observer: CancellationToken,
    user: String,
    label: String,
    expires: Instant,
}
impl Source {
    fn account(&self) -> &str {
        &self.original.owner.owner().account_id
    }
    fn current(&self, service: &Service) -> Result<()> {
        self.original.control(&service.core, &service.stop)?;
        if self.scope.revoked.is_cancelled()
            || self.caller.is_cancelled()
            || self.observer.is_cancelled()
            || Instant::now() >= self.expires
        {
            return Err(Failure::Conflict);
        }
        Ok(())
    }
    fn new_scope(mut self, scope: Arc<Scope>) -> Self {
        self.scope = scope;
        self
    }
}
enum Authority {
    Read(Box<OwnProfileReview>),
    Reviewed(Box<OwnProfileUpdate>),
}
pub(super) struct Context {
    source: Source,
    authority: Authority,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Pending,
    Acknowledged,
    Refused,
    Unknown,
}
impl Status {
    fn name(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Acknowledged => "acknowledged",
            Self::Refused => "refused",
            Self::Unknown => "unknown",
        }
    }
}
pub(super) struct Receipt {
    source: Source,
    caller: CancellationToken,
    status: Status,
}
impl Registry {
    pub(super) fn context_count(&self) -> usize {
        self.entries.len() + self.contact_entries.len() + self.own_contexts.len()
    }
    pub(super) fn context_token_used(&self, value: &str) -> bool {
        self.entries.contains_key(value)
            || self.contact_entries.contains_key(value)
            || self.own_contexts.contains_key(value)
            || self.own_receipts.contains_key(value)
    }
    pub(super) fn prune_own(&mut self) {
        self.own_contexts.retain(|_, context| {
            !context.source.scope.revoked.is_cancelled()
                && !context.source.caller.is_cancelled()
                && !context.source.observer.is_cancelled()
                && !context.source.original.owner.is_revoked()
                && Instant::now() < context.source.expires
                && match &context.authority {
                    Authority::Read(read) => read.is_current(),
                    Authority::Reviewed(review) => review.is_current(),
                }
        });
        self.own_scopes
            .retain(|_, scope| Arc::strong_count(scope) > 1);
    }
    pub(super) fn close_own(&mut self) {
        for scope in self.own_scopes.values() {
            scope.revoked.cancel();
        }
        self.own_contexts.clear();
        self.own_scopes.clear();
        for receipt in self.own_receipts.values_mut() {
            if receipt.status == Status::Pending {
                receipt.status = Status::Unknown;
            }
        }
    }
    pub(super) fn invalidate_own(&mut self, account: &str) {
        if let Some(scope) = self.own_scopes.remove(account) {
            scope.revoked.cancel();
        }
        self.own_contexts
            .retain(|_, context| context.source.account() != account);
        for receipt in self.own_receipts.values_mut() {
            if receipt.source.account() == account && receipt.status == Status::Pending {
                receipt.status = Status::Unknown;
            }
        }
    }
    fn own_scope(&mut self, account: &str) -> Arc<Scope> {
        self.own_scopes
            .entry(account.to_owned())
            .or_insert_with(|| {
                Arc::new(Scope {
                    revoked: CancellationToken::new(),
                })
            })
            .clone()
    }
    fn fresh_own(&self) -> Result<String> {
        let value = token().ok_or(Failure::Internal)?;
        if self.context_token_used(&value) {
            return Err(Failure::Conflict);
        }
        Ok(value)
    }
    fn own_targets(&self, account: Option<&str>) -> Vec<(String, String, String)> {
        self.own_contexts
            .values()
            .map(|c| &c.source)
            .chain(self.own_receipts.values().map(|r| &r.source))
            .filter(|source| account.is_none_or(|id| source.account() == id))
            .map(|source| {
                (
                    source.original.owner.owner().plugin_id.clone(),
                    source.account().to_owned(),
                    source.user.clone(),
                )
            })
            .collect()
    }
    fn receipt(&mut self, service: &Service, attempt: &str) -> Result<Value> {
        let receipt = self.own_receipts.get_mut(attempt).ok_or(Failure::Missing)?;
        if receipt.status == Status::Pending
            && (receipt.caller.is_cancelled() || receipt.source.current(service).is_err())
        {
            receipt.status = Status::Unknown;
        }
        bounded(
            json!({"attempt":attempt,"accountId":receipt.source.account(),"userId":receipt.source.user,"status":receipt.status.name()}),
        )
    }
}
struct Caller(Option<CancellationToken>);
impl Drop for Caller {
    fn drop(&mut self) {
        if let Some(token) = self.0.take() {
            token.cancel();
        }
    }
}
enum Intent {
    Read { account: String },
    Final { account: String, context: String },
}
pub(in crate::pinned) struct Job {
    intent: Intent,
    scope: Option<Arc<Scope>>,
    source: Option<Source>,
    update: Option<Box<OwnProfileUpdate>>,
    guard: Option<Arc<UserGuard>>,
    caller: CancellationToken,
    deadline: Instant,
    attempt: Option<String>,
    notified: BTreeSet<(String, String)>,
}
impl Job {
    fn notice_once(&mut self, service: &Service, account: &str, user: &str) {
        // Admission and later first-self discovery are one operation. Keep its
        // revocation notice unique without hiding another operation's notice.
        if self.notified.insert((account.to_owned(), user.to_owned())) {
            service.own_profile_notice(account, user);
        }
    }
    pub(in crate::pinned) fn admit(mut self, service: &Service) -> Result<Self> {
        if self.caller.is_cancelled() || Instant::now() >= self.deadline {
            return Err(Failure::Conflict);
        }
        let account = match &self.intent {
            Intent::Read { account } | Intent::Final { account, .. } => account.clone(),
        };
        let mut registry = lock(&service.user_controls);
        registry.prune();
        if registry.users.iter().any(|(_, id, _)| id == &account) {
            return Err(Failure::Conflict);
        }
        let (source, update, attempt) = if let Intent::Final { context, .. } = &self.intent {
            let known = registry
                .own_contexts
                .get(context)
                .filter(|c| c.source.account() == account)
                .ok_or(Failure::Conflict)?;
            known.source.current(service)?;
            if !matches!(&known.authority,Authority::Reviewed(review) if review.is_current()) {
                return Err(Failure::Conflict);
            }
            if registry.own_receipts.len() >= RECEIPTS {
                return Err(Failure::Conflict);
            }
            let attempt = registry.fresh_own()?;
            let Context { source, authority } = registry
                .own_contexts
                .remove(context)
                .ok_or(Failure::Conflict)?;
            let Authority::Reviewed(update) = authority else {
                return Err(Failure::Conflict);
            };
            (Some(source), Some(update), Some(attempt))
        } else {
            (None, None, None)
        };
        let targets = registry.own_targets(Some(&account));
        registry.invalidate_account(&account);
        let scope = registry.own_scope(&account);
        let key = (String::new(), account.clone(), "own-profile".into());
        registry.users.insert(key.clone());
        self.guard = Some(Arc::new(UserGuard {
            registry: service.user_controls.clone(),
            key,
        }));
        self.scope = Some(scope.clone());
        if let Some(source) = source {
            let source = source.new_scope(scope);
            self.deadline = self.deadline.min(source.expires);
            let attempt = attempt.ok_or(Failure::Internal)?;
            bounded(
                json!({"attempt":attempt,"accountId":source.account(),"userId":source.user,"status":"pending"}),
            )?;
            registry.own_receipts.insert(
                attempt.clone(),
                Receipt {
                    source: source.clone(),
                    caller: self.caller.clone(),
                    status: Status::Pending,
                },
            );
            self.source = Some(source);
            self.update = update;
            self.attempt = Some(attempt);
        }
        drop(registry);
        for (_, account, user) in targets {
            self.notice_once(service, &account, &user);
        }
        let photo_targets = lock(&service.photo_contexts).self_targets(Some(&account));
        for (account, user) in photo_targets {
            self.notice_once(service, &account, &user);
        }
        if let Some((account, user)) = self
            .source
            .as_ref()
            .map(|s| (s.account().to_owned(), s.user.clone()))
        {
            self.notice_once(service, &account, &user);
        }
        Ok(self)
    }
    pub(in crate::pinned) fn pending(&self, service: &Service) -> Option<Value> {
        self.attempt
            .as_ref()
            .and_then(|attempt| lock(&service.user_controls).receipt(service, attempt).ok())
    }
    pub(in crate::pinned) fn caller_lost(&self) {
        self.caller.cancel();
    }
}
impl Service {
    // Photo reads share owner/run/self checks but have distinct per-target
    // revocation. An own edit must not close another person's photo session.
    pub(in crate::pinned) fn photo_original(
        &self,
        owner: AccountStorageObservation,
        run: CancellationToken,
        caps: Arc<Capabilities>,
    ) -> Result<Original> {
        let mut original = self.user_original(owner, run, caps)?;
        original.scope = Arc::new(Scope {
            revoked: CancellationToken::new(),
        });
        Ok(original)
    }
    fn own_profile_notice(&self, account: &str, user: &str) {
        lock(&self.photo_contexts).invalidate_user(account, user);
        self.viewer.invalidate_profile_photo(account, user);
        let _ = self.changes.send(crate::Invalidation::ProfileInvalidated {
            account_id: account.into(),
            user_id: user.into(),
        });
    }
    pub(crate) fn invalidate_own_profile_external(
        &self,
        account: Option<&str>,
        photo_user: Option<&str>,
    ) {
        let mut targets = {
            let mut registry = lock(&self.user_controls);
            let targets = registry.own_targets(account);
            let accounts: BTreeSet<_> = registry
                .own_scopes
                .keys()
                .filter(|id| account.is_none_or(|a| a == id.as_str()))
                .cloned()
                .chain(account.map(str::to_owned))
                .collect();
            for id in accounts {
                registry.invalidate_own(&id);
            }
            targets
        };
        for (id, user) in lock(&self.photo_contexts).self_targets(account) {
            targets.push((String::new(), id, user));
        }
        let mut notices = BTreeSet::new();
        for (plugin, id, user) in targets {
            if !plugin.is_empty() {
                self.core
                    .host()
                    .invalidate_own_profile_authority(&plugin, &id);
            }
            notices.insert((id, user));
        }
        if let (Some(account), Some(user)) = (account, photo_user) {
            notices.insert((account.to_owned(), user.to_owned()));
        }
        for (account, user) in notices {
            self.own_profile_notice(&account, &user);
        }
    }
    pub(crate) async fn read_own_profile_edit(
        self: &Arc<Self>,
        account: String,
        caller: CancellationToken,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&account);
        if !is_valid_id(&account) {
            return Err(Failure::Invalid);
        }
        let cancel = caller.child_token();
        let mut caller = Caller(Some(cancel.clone()));
        let result = self
            .admit(super::super::Job::OwnProfileEdit(Box::new(Job {
                intent: Intent::Read { account },
                scope: None,
                source: None,
                update: None,
                guard: None,
                caller: cancel,
                deadline: Instant::now() + DEADLINE,
                attempt: None,
                notified: BTreeSet::new(),
            })))
            .await;
        if result.is_ok() {
            caller.0 = None;
        }
        result
    }
    pub(crate) fn review_own_profile_update(
        &self,
        account: String,
        context: String,
        change: Change,
        caller: CancellationToken,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&account);
        if !is_valid_id(&account) || !opaque(&context) || caller.is_cancelled() {
            return Err(Failure::Invalid);
        }
        let mut registry = lock(&self.user_controls);
        registry.prune();
        if registry.users.iter().any(|(_, id, _)| id == &account) {
            return Err(Failure::Conflict);
        }
        let known = registry
            .own_contexts
            .get(&context)
            .filter(|c| c.source.account() == account)
            .ok_or(Failure::Conflict)?;
        known.source.current(self)?;
        if !matches!(&known.authority,Authority::Read(read) if read.can_edit()) {
            return Err(Failure::Conflict);
        }
        let Context { source, authority } = registry
            .own_contexts
            .remove(&context)
            .ok_or(Failure::Conflict)?;
        let Authority::Read(read) = authority else {
            return Err(Failure::Conflict);
        };
        // Consume the retained Host read before sibling invalidation, including
        // a rejected local patch. Never externally revoke the selected tuple.
        let update = change.patch().and_then(|mut patch| {
            let before = read.fields().ok_or(Failure::Conflict)?;
            if patch.first_name.as_ref() == Some(&before.first_name) {
                patch.first_name = None;
            }
            if patch.last_name.as_ref() == Some(&before.last_name) {
                patch.last_name = None;
            }
            if patch.bio.as_ref() == Some(&before.bio) {
                patch.bio = None;
            }
            self.core
                .host()
                .review_original_own_profile_update(*read, patch)
                .map_err(|error| Failure::from(&error))
        });
        if update.is_err() {
            self.core.host().invalidate_own_profile_authority(
                &source.original.owner.owner().plugin_id,
                &account,
            );
        }
        registry.invalidate_account(&account);
        self.own_profile_notice(&account, &source.user);
        let update = update?;
        let before = fields(update.before());
        let after = fields(update.after());
        let changed: Vec<_> = [
            (
                "firstName",
                &update.before().first_name,
                &update.after().first_name,
            ),
            (
                "lastName",
                &update.before().last_name,
                &update.after().last_name,
            ),
            ("bio", &update.before().bio, &update.after().bio),
        ]
        .into_iter()
        .filter_map(|(name, a, b)| (a != b).then_some(name))
        .collect();
        let next = registry.fresh_own()?;
        if next == context {
            return Err(Failure::Conflict);
        }
        bounded(
            json!({"accountId":account,"userId":source.user,"accountLabel":source.label,"before":before,"after":after,"changedFields":changed,"context":next}),
        )?;
        let mut source = source.new_scope(registry.own_scope(&account));
        source.observer = caller.child_token();
        source.current(self)?;
        registry.own_contexts.insert(
            next.clone(),
            Context {
                source: source.clone(),
                authority: Authority::Reviewed(Box::new(update)),
            },
        );
        drop(registry);
        Ok(
            json!({"accountId":account,"userId":source.user,"accountLabel":source.label,"before":before,"after":after,"changedFields":changed,"context":next}),
        )
    }
    pub(crate) fn discard_own_profile_update(
        &self,
        account: String,
        context: String,
    ) -> Result<Value> {
        if !is_valid_id(&account) || !opaque(&context) {
            return Err(Failure::Invalid);
        }
        let mut registry = lock(&self.user_controls);
        let Some(known) = registry
            .own_contexts
            .get(&context)
            .filter(|c| c.source.account() == account)
        else {
            return Ok(Value::Null);
        };
        let current = known.source.current(self).is_ok()
            && registry
                .own_scopes
                .get(&account)
                .is_some_and(|scope| Arc::ptr_eq(scope, &known.source.scope))
            && match &known.authority {
                Authority::Read(read) => read.is_current(),
                Authority::Reviewed(review) => review.is_current(),
            };
        let Context { source, .. } = registry
            .own_contexts
            .remove(&context)
            .ok_or(Failure::Conflict)?;
        source.scope.revoked.cancel();
        drop(registry);
        // A late discard of an old lineage must never poison a newer editor.
        if current {
            self.core.host().invalidate_own_profile_authority(
                &source.original.owner.owner().plugin_id,
                &account,
            );
            self.own_profile_notice(&account, &source.user);
        }
        Ok(Value::Null)
    }
    pub(crate) async fn update_own_profile(
        self: &Arc<Self>,
        account: String,
        context: String,
        caller: CancellationToken,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&account);
        if !is_valid_id(&account) || !opaque(&context) {
            return Err(Failure::Invalid);
        }
        let cancel = caller.child_token();
        let mut caller = Caller(Some(cancel.clone()));
        let result = self
            .admit(super::super::Job::OwnProfileEdit(Box::new(Job {
                intent: Intent::Final { account, context },
                scope: None,
                source: None,
                update: None,
                guard: None,
                caller: cancel,
                deadline: Instant::now() + DEADLINE,
                attempt: None,
                notified: BTreeSet::new(),
            })))
            .await;
        if result.is_ok() {
            caller.0 = None;
        }
        result
    }
    pub(crate) fn own_profile_update_status(&self, attempt: String) -> Result<Value> {
        if !opaque(&attempt) {
            return Err(Failure::Invalid);
        }
        lock(&self.user_controls).receipt(self, &attempt)
    }
    pub(in crate::pinned) async fn own_profile_edit_work(
        self: &Arc<Self>,
        job: Job,
        life: Arc<Life>,
    ) -> Result<Value> {
        if let Some(attempt) = job.attempt.clone() {
            let result = AssertUnwindSafe(self.own_profile_final_work(job, life))
                .catch_unwind()
                .await
                .unwrap_or(Status::Unknown);
            let mut registry = lock(&self.user_controls);
            if let Some(receipt) = registry.own_receipts.get_mut(&attempt) {
                receipt.status = if receipt.status == Status::Pending {
                    result
                } else {
                    Status::Unknown
                };
            }
            registry.receipt(self, &attempt)
        } else {
            self.own_profile_read_work(job, life).await
        }
    }
    fn own_job_live(&self, job: &Job) -> Result<()> {
        if self.stop.is_cancelled()
            || job.caller.is_cancelled()
            || job
                .scope
                .as_ref()
                .is_none_or(|scope| scope.revoked.is_cancelled())
            || Instant::now() >= job.deadline
        {
            return Err(Failure::Conflict);
        }
        Ok(())
    }
    async fn own_profile_read_work(self: &Arc<Self>, mut job: Job, life: Arc<Life>) -> Result<Value> {
        let Intent::Read { account } = &job.intent else {
            return Err(Failure::Internal);
        };
        let account = account.clone();
        self.own_job_live(&job)?;
        let owner = self
            .core
            .accounts()
            .storage_observation_for(&account)
            .await?;
        self.own_job_live(&job)?;
        let plugin = &owner.owner().plugin_id;
        let caps = self
            .core
            .host()
            .plugin_state(plugin)
            .and_then(|state| state.capabilities().cloned())
            .ok_or(Failure::Unavailable)?;
        let run = self
            .core
            .host()
            .running_account_token(plugin, &account)
            .ok_or(Failure::Unavailable)?;
        let original = self.user_original(owner.clone(), run, caps)?;
        original.control(&self.core, &self.stop)?;
        if original.known_self().is_none() || !original.caps.has("profile.edit") {
            let binding = self
                .core
                .accounts()
                .storage_binding_for_observation(&owner)
                .await?;
            self.own_job_live(&job)?;
            let service = self.clone();
            let held = original.clone();
            let account = account.clone();
            let label = owner.owner().label.clone().unwrap_or_default();
            let user = original.known_self().map(str::to_owned);
            let value=self.read("own_profile_unavailable",life,binding,move|_| {
                held.control(&service.core,&service.stop)?;
                bounded(json!({"accountId":account,"userId":user,"accountLabel":label,"profile":null,"context":null,"canEdit":false}))
            }).await?;
            self.own_job_live(&job)?;
            original.control(&self.core, &self.stop)?;
            return Ok(value);
        }
        let origin = self
            .core
            .host()
            .capture_own_profile_origin(owner)
            .await
            .map_err(|error| Failure::from(&error))?;
        self.own_job_live(&job)?;
        let source = Source {
            user: origin.self_id().to_owned(),
            label: origin.storage().owner().label.clone().unwrap_or_default(),
            original,
            scope: job.scope.clone().ok_or(Failure::Internal)?,
            caller: job.caller.clone(),
            observer: job.caller.clone(),
            expires: job.deadline,
        };
        source.current(self)?;
        job.notice_once(self, &account, &source.user);
        let actual: ch_core::host::OwnProfileWorkOwner =
            Arc::new((life.clone(), job.guard.clone()));
        let cancel = job.caller.child_token();
        let call = self.core.host().read_original_own_profile(
            &origin,
            cancel.clone(),
            actual.clone(),
            job.deadline,
        );
        tokio::pin!(call);
        let result = tokio::select! {biased;_=self.stop.cancelled()=>{cancel.cancel();call.as_mut().await},_=source.scope.revoked.cancelled()=>{cancel.cancel();call.as_mut().await},_=tokio::time::sleep_until(tokio::time::Instant::from_std(job.deadline))=>{cancel.cancel();call.as_mut().await},result=call.as_mut()=>result};
        let read = result.map_err(|error| Failure::from(&error))?;
        self.own_job_live(&job)?;
        source.current(self)?;
        let source = Source {
            expires: read.expires_at(),
            ..source
        };
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(read.origin().storage())
            .await?;
        source.current(self)?;
        if !read.is_current() {
            return Err(Failure::Conflict);
        }
        let service = self.clone();
        let registry = self.user_controls.clone();
        let held = source.clone();
        let caller = job.caller.clone();
        let (value,issued)=self.read("own_profile_projection",life,binding,move|_| {
            let _actual=actual;held.current(&service)?;
            if caller.is_cancelled()||!read.is_current() {return Err(Failure::Conflict);}
            let profile=read.fields().map(fields);let can_edit=read.can_edit();
            bounded(json!({"accountId":held.account(),"userId":held.user,"accountLabel":held.label,"profile":profile,"context":null,"canEdit":false}))?;
            let (_,review)=read.into_parts();
            let mut registry=lock(&registry);registry.prune();held.current(&service)?;
            let context=if can_edit&&registry.context_count()<CONTEXTS {let token=registry.fresh_own()?;registry.own_contexts.insert(token.clone(),Context {source:held.clone(),authority:Authority::Read(Box::new(review))});Some(token)}else{None};
            let value=bounded(json!({"accountId":held.account(),"userId":held.user,"accountLabel":held.label,"profile":profile,"context":context,"canEdit":context.is_some()}))?;
            Ok((value,context))
        }).await?;
        if let Err(error) = source.current(self).and_then(|_| self.own_job_live(&job)) {
            if let Some(context) = issued {
                let _ = self.discard_own_profile_update(source.account().to_owned(), context);
            }
            return Err(error);
        }
        Ok(value)
    }
    async fn own_profile_final_work(self: &Arc<Self>, mut job: Job, life: Arc<Life>) -> Status {
        let result:Result<Status>=async {
            self.own_job_live(&job)?;let source=job.source.as_ref().ok_or(Failure::Internal)?.clone();source.current(self)?;
            let update=job.update.take().ok_or(Failure::Internal)?;
            if !update.is_current() {return Err(Failure::Conflict);}
            let binding=self.core.accounts().storage_binding_for_observation(update.origin().storage()).await?;
            self.own_job_live(&job)?;source.current(self)?;
            let expected=source.clone();let service=self.clone();
            self.read("own_profile_final_check",life.clone(),binding,move|_|expected.current(&service)).await?;
            self.own_job_live(&job)?;source.current(self)?;
            let actual:ch_core::host::OwnProfileWorkOwner=Arc::new((life.clone(),job.guard.clone()));
            let cancel=job.caller.child_token();
            let call=self.core.host().update_original_own_profile(*update,cancel.clone(),actual.clone());tokio::pin!(call);
            let outcome=tokio::select! {biased;_=self.stop.cancelled()=>{cancel.cancel();call.as_mut().await},_=source.scope.revoked.cancelled()=>{cancel.cancel();call.as_mut().await},_=tokio::time::sleep_until(tokio::time::Instant::from_std(job.deadline))=>{cancel.cancel();call.as_mut().await},outcome=call.as_mut()=>outcome}.map_err(|_|Failure::OutcomeUnknown)?;
            #[cfg(test)] self.at("own_profile_final_reply");
            self.own_job_live(&job)?;source.current(self)?;
            let (storage,current,status)=match &outcome {OwnProfileOutcome::Acknowledged(ack)=>(ack.origin().storage().clone(),ack.is_current(),Status::Acknowledged),OwnProfileOutcome::Refused(refusal)=>(refusal.origin().storage().clone(),refusal.is_current(),Status::Refused)};
            if !current {return Err(Failure::OutcomeUnknown);}
            let binding=self.core.accounts().storage_binding_for_observation(&storage).await?;
            self.own_job_live(&job)?;source.current(self)?;
            let expected=source.clone();let service=self.clone();let caller=job.caller.clone();
            self.read("own_profile_final_projection",life,binding,move|_| {
                let (_actual,outcome)=(actual,outcome);expected.current(&service)?;
                if caller.is_cancelled()||!match &outcome {OwnProfileOutcome::Acknowledged(ack)=>ack.is_current(),OwnProfileOutcome::Refused(refusal)=>refusal.is_current()} {return Err(Failure::OutcomeUnknown);}Ok(status)
            }).await?;
            self.own_job_live(&job)?;source.current(self)?;Ok(status)
        }.await;
        result.unwrap_or(Status::Unknown)
    }
}
#[cfg(all(test, target_os = "linux"))]
#[path = "own_profile_tests.rs"]
mod tests;
