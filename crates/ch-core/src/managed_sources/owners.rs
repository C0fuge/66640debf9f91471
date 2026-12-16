//! Shared owner lifetime and input metadata. Closing never proves reader closure.
use super::{Error, StageIdentity};
use crate::runtime::AccountStorageObservation;
use crate::managed_stage::{AccountRootAnchor, AccountRootIdentity,catalog::{PrivateByteCatalog,OwnerCatalogCheck}};
use std::{collections::HashMap,os::unix::ffi::OsStrExt,path::PathBuf,sync::{Arc,Mutex,PoisonError,Weak}};

const RECORDS: usize = 256;
const CLOSINGS: usize = 256;

struct Record {
    owner: AccountStorageObservation,
    id: Option<i64>,
    identity: Option<StageIdentity>,
    dispatched: bool,
    #[cfg(test)]
    dispatch_checks: usize,
    native:Option<crate::outbox::NativeSourceObservation>,
    retiring:bool,
    deferred:Option<(i64,std::time::Instant)>,
}

#[derive(Default)]
struct State {
    stopped: bool,
    pending: HashMap<String, AccountStorageObservation>,
    records: HashMap<String, Record>,
    // Restored namespaces are negative-only. No newly minted Gate/epoch may
    // convert historical uncertainty into reader, dispatch or removal authority.
    recovered: HashMap<String,PathBuf>,
    // Namespace keys, not one accumulating entry for every revoked Gate generation.
    closing: HashMap<PathBuf, Closing>,
}
struct Closing { original:AccountStorageObservation, anchor:Option<AccountRootIdentity> }

/// Opaque Core-issued negative barrier handle retained by the actual Accounts clone.
/// Contains no Sources/Accounts backreference, descriptor, storage guard or network task.
#[derive(Clone)]
pub(crate) struct OwnerBarriers(Arc<Mutex<State>>,Arc<PrivateByteCatalog>);

impl OwnerBarriers {
    pub(crate) fn observe_native(&self,observed:crate::outbox::NativeSourceObservation)->Result<(),Error> {
        let mut state=self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.stopped {return Err(Error::Closed);}
        let record=state.records.get_mut(observed.stage()).ok_or(Error::Conflict)?;
        if !record.dispatched || record.native.is_some() || record.retiring
            || !record.id.zip(record.identity.as_ref()).is_some_and(|(id,identity)|observed.matches_source(id,identity,&record.owner))
        {return Err(Error::Conflict);}
        record.native=Some(observed);Ok(())
    }
    pub(crate) fn deferred_retirement(&self)->bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).records.values()
            .any(|r|!r.retiring && r.native.is_some() && r.deferred.is_some())
    }
    // Scheduling cursor only: the actual stored observation selects the source.
    // No caller-supplied ID, JSON or boolean can provide this reservation.
    pub(crate) fn take_retirement(&self,after:i64,revision:Option<i64>)->Result<Option<NativeRetirement>,Error> {
        let mut state=self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.stopped {return Err(Error::Closed);}
        let eligible=|record:&&Record|record.dispatched && !record.retiring
            && record.identity.as_ref().is_some_and(|identity|!identity.manifest().is_group_photo())
            && record.native.as_ref().is_some_and(|native|native.current() && native.evidence().is_some())
            && record.deferred.is_none_or(|(old,deadline)|revision.is_some_and(|current|current!=old) || std::time::Instant::now()>=deadline)
            && !record.owner.is_revoked() && !state.closing.contains_key(record.owner.namespace());
        let selected=state.records.values().filter(eligible).filter_map(|r|r.id).filter(|id|*id>after).min()
            .or_else(||state.records.values().filter(eligible).filter_map(|r|r.id).min());
        let Some(id)=selected else {return Ok(None);};
        let (stage,record)=state.records.iter_mut().find(|(_,r)|r.id==Some(id)).ok_or(Error::Conflict)?;
        let identity=record.identity.clone().ok_or(Error::Conflict)?;
        let native=record.native.take().ok_or(Error::Conflict)?;
        if !native.matches_source(id,&identity,&record.owner) {record.retiring=true;return Err(Error::Conflict);}
        record.retiring=true;
        Ok(Some(NativeRetirement {barriers:self.clone(),stage:stage.clone(),owner:record.owner.clone(),id,identity,
            native:Some(native),retryable:true}))
    }
    #[cfg(test)]
    pub(crate) fn native_observations_for_test(&self)->usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).records.values().filter(|record|record.native.is_some()).count()
    }
    // Negative-only handoff from actual owned retirement. Never removes a Source
    // or authorizes reads/dispatch, and overflow closes rather than loses denies.
    pub(crate) fn retain_unknown(&self,binding:&crate::runtime::AccountStorageBinding,stage:&str) {
        let mut state=self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let root=binding.observation().namespace().to_owned();
        if !crate::managed_stage::manifest::hex(stage,32)
            || state.recovered.get(stage).is_some_and(|old|old!=&root)
            || (!state.recovered.contains_key(stage)
                && state.pending.len()+state.records.len()+state.recovered.len()>=RECORDS)
        {state.stopped=true;return;}
        state.recovered.insert(stage.to_owned(),root);
    }
    pub(super) fn new(catalog:Arc<PrivateByteCatalog>) -> Self { Self(Arc::new(Mutex::new(State::default())),catalog) }
    pub(crate) fn take_dispatch(&self,client:&str) -> Result<SourceInput,Error> {
        let mut state=self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.stopped {return Err(Error::Closed);}
        let stage=state.records.iter().find_map(|(stage,record)|record.identity.as_ref()
            .filter(|identity|identity.manifest().client_id==client).map(|_|stage.clone())).ok_or(Error::Conflict)?;
        #[cfg(test)]
        if let Some(record)=state.records.get_mut(&stage) {record.dispatch_checks+=1;}
        // Publication precedes consuming/dropping the actual admission claim.
        // A worker already running for this account must not burn its one
        // native selection while that same claim still owns the stage flock.
        if state.pending.contains_key(&stage) {return Err(Error::Busy);}
        let record=state.records.get(&stage).ok_or(Error::Conflict)?;
        if record.identity.as_ref().is_some_and(|identity|identity.manifest().is_group_photo())
            || record.dispatched || record.native.is_some() || record.retiring || record.owner.is_revoked() || state.closing.contains_key(record.owner.namespace()) {
            return Err(Error::Busy);
        }
        let input=SourceInput {barriers:self.clone(),stage:stage.clone(),owner:record.owner.clone(),
            id:record.id.ok_or(Error::Conflict)?,identity:record.identity.clone().ok_or(Error::Conflict)?};
        state.records.get_mut(&stage).ok_or(Error::Conflict)?.dispatched=true;
        Ok(input)
    }
    pub(super) fn restore(&self,recovered:super::restore::Recovered) -> Result<(),Error> {
        let mut state=self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.stopped || !state.pending.is_empty() || !state.records.is_empty() || !state.recovered.is_empty() {
            return Err(Error::Conflict);
        }
        state.recovered=recovered.roots;
        Ok(())
    }

    pub(crate) async fn prepare_generic(&self, jobs:&super::OwnedJobs, method:&str,
        params:&serde_json::Value) -> Result<Option<crate::managed_stage::catalog::ExternalInputs>,Error> {
        if !file_input(method,params) { return Ok(None); }
        {
            let state=self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if state.stopped { return Err(Error::Closed); }
            if !state.recovered.is_empty() { return Err(Error::Busy); }
        }
        let paths=input_paths(method,params)?;
        let catalog=self.1.clone();
        jobs.run(move||catalog.external_inputs(paths)).await?
            .map(Some).map_err(|_|Error::Busy)
    }

    // Protection precedes the first source birth: an empty registry never bypasses
    // private-input checks. Outside inputs require a fresh actual observation.
    // Publication is the actual nonblocking writer.try_send, under the SAME
    // reservation lock as pending admission. No DB/FS/await runs in this closure.
    pub(crate) fn generic_frame<R>(&self, method: &str, params: &serde_json::Value,
        external:Option<&crate::managed_stage::catalog::ExternalInputs>,
        publish: impl FnOnce() -> R) -> Result<R, Error> {
        if !file_input(method, params) { return Ok(publish()); }
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.stopped { return Err(Error::Closed); }
        if !state.recovered.is_empty() { return Err(Error::Busy); }
        let paths=input_paths(method,params)?;
        let result=self.1.external_frame(external.ok_or(Error::Busy)?, &paths,publish)
            .map_err(|_|Error::Busy);
        drop(state);
        result
    }

    pub(crate) fn check_creation(&self,binding:&crate::runtime::AccountStorageBinding)->Result<(),Error> {
        let state=self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.stopped || binding.is_revoked() || state.closing.contains_key(binding.observation().namespace()) {
            return Err(Error::Closed);
        }
        self.1.mutations().check_binding(binding).map_err(|_|Error::Conflict)
    }

    pub(super) fn reserve(&self, owner: AccountStorageObservation, stage: String) -> Result<Reservation, Error> {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.stopped || owner.is_revoked() || state.closing.contains_key(owner.namespace()) {
            return Err(Error::Closed);
        }
        if state.pending.contains_key(&stage) || state.records.contains_key(&stage) || state.recovered.contains_key(&stage) { return Err(Error::Conflict); }
        if state.pending.len()+state.records.len()+state.recovered.len() >= RECORDS { return Err(Error::Busy); }
        state.pending.insert(stage.clone(),owner.clone());
        Ok(Reservation { state:Arc::downgrade(&self.0),owner,stage,settled:false })
    }

    pub(super) fn stop(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).stopped=true;
    }

    pub(crate) fn begin_close(&self, original: AccountStorageObservation, anchor:Option<&AccountRootAnchor>) -> Result<OwnerClose, Error> {
        let mut state=self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let root=original.namespace().to_owned();
        if let Some(existing)=state.closing.get(&root) {
            if existing.original != original { return Err(Error::Conflict); }
        } else {
            if state.closing.len() >= CLOSINGS { return Err(Error::Busy); }
            state.closing.insert(root.clone(),Closing {original:original.clone(),anchor:anchor.map(|a|a.identity().clone())});
        }
        Ok(OwnerClose { barriers:self.clone(),root,original })
    }

    #[cfg(test)]
    pub(crate) fn census(&self) -> (usize,usize,usize) {
        let state=self.0.lock().unwrap();
        (state.pending.len(),state.records.values().filter(|r|r.id.is_some()).count(),
            state.records.values().filter(|r|r.id.is_none()).count()+state.recovered.len())
    }
    #[cfg(test)]
    pub(crate) fn closing_count(&self) -> usize { self.0.lock().unwrap().closing.len() }
    #[cfg(test)]
    pub(crate) fn dispatch_state_for_test(&self,client:&str)->Option<(bool,usize)> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).records.values()
            .find(|record|record.identity.as_ref().is_some_and(|identity|identity.manifest().client_id==client))
            .map(|record|(record.dispatched,record.dispatch_checks))
    }

}

fn file_input(method: &str, params: &serde_json::Value) -> bool {
    match method {
        // Required inputs: malformed/missing/relative inputs do not bypass the
        // barrier. Album members need not be traversed to deny this whole route.
        "messages.send_file" | "messages.send_album" => true,
        "messages.edit" | "group.edit_photo" => params.get("path").is_some_and(|v| !v.is_null()),
        "profile.update" => params.get("photo_path").is_some_and(|v| !v.is_null()),
        // Vendor inputs have no reviewed schema; never infer independence from
        // a key name or allow arbitrary nesting to escape this deny boundary.
        _ => method.starts_with("x-"),
    }
}

fn input_paths(method:&str,params:&serde_json::Value) -> Result<Vec<String>,Error> {
    let path=|value:Option<&serde_json::Value>| -> Result<String,Error> {
        value.and_then(|v|v.as_str()).filter(|v|!v.is_empty() && v.len()<=4096)
            .map(str::to_owned).ok_or(Error::Conflict)
    };
    match method {
        "messages.send_file"|"messages.edit"|"group.edit_photo" => Ok(vec![path(params.get("path"))?]),
        "profile.update" => Ok(vec![path(params.get("photo_path"))?]),
        "messages.send_album" => {
            let items=params.get("items").and_then(|v|v.as_array())
                .filter(|items|(2..=10).contains(&items.len())).ok_or(Error::Conflict)?;
            items.iter().map(|item|path(item.get("path"))).collect()
        }
        _=>Err(Error::Conflict),
    }
}

pub(crate) struct OwnerClose {
    barriers:OwnerBarriers,
    root:PathBuf,
    original:AccountStorageObservation,
}

impl OwnerClose {
    // Runs only inside the already counted actual owner blocking worker, after
    // old storage leases have drained. Never trusts manifest scope/client hints.
    pub(crate) fn fresh_catalog(&self) -> crate::managed_stage::Result<OwnerCatalogCheck> {
        let folder=self.root.file_name().ok_or(crate::managed_stage::Error::Integrity)?.as_bytes();
        self.barriers.1.check_owner(folder)
    }

    pub(crate) fn matches_anchor(&self, anchor:&AccountRootAnchor) -> bool {
        let state=self.barriers.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.closing.get(&self.root).is_some_and(|entry|
            entry.original==self.original && entry.anchor.as_ref()==Some(anchor.identity()))
    }

    pub(crate) fn in_use(&self) -> bool {
        let state=self.barriers.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.pending.values().any(|owner|owner.namespace()==self.root.as_path())
            || state.records.values().any(|record|record.owner.namespace()==self.root.as_path())
            || state.recovered.values().any(|root|root==&self.root)
    }

    // Caller is Accounts' owned removal under its membership/lifecycle and old
    // storage writer, AFTER exact owner/root-anchor/current-Gate confirmation.
    pub(crate) fn rearmed(&self, fresh:&AccountStorageObservation, anchor:&AccountRootAnchor) -> Result<(), Error> {
        let old=self.original.owner();let next=fresh.owner();
        if !self.original.is_revoked() || fresh.is_revoked() || fresh==&self.original
            || fresh.namespace()!=self.root.as_path() || old.account_id!=next.account_id
            || old.plugin_id!=next.plugin_id || old.created_at!=next.created_at
        { return Err(Error::Conflict); }
        let mut state=self.barriers.0.lock().unwrap_or_else(PoisonError::into_inner);
        let entry=state.closing.get(&self.root).ok_or(Error::Conflict)?;
        if entry.original!=self.original || entry.anchor.as_ref()!=Some(anchor.identity()) { return Err(Error::Conflict); }
        state.closing.remove(&self.root);
        Ok(())
    }

    // No source permission comes from deletion. Clear just this close reservation;
    // known source/unknown records are never removed here.
    pub(crate) fn deleted(&self) -> Result<(), Error> {
        if self.in_use() { return Err(Error::Conflict); }
        self.complete()
    }

    fn complete(&self) -> Result<(), Error> {
        let mut state=self.barriers.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.closing.get(&self.root).map(|entry|&entry.original)!=Some(&self.original) { return Err(Error::Conflict); }
        state.closing.remove(&self.root);
        Ok(())
    }
    // Drop intentionally leaves the namespace denied after an ambiguous failure.
}

pub(crate) struct Reservation {
    state:Weak<Mutex<State>>,
    owner:AccountStorageObservation,
    stage:String,
    settled:bool,
}

impl Reservation {
    pub(crate) fn publish(&mut self,id:i64,identity:StageIdentity) -> Result<(),Error> {
        let shared=self.state.upgrade().ok_or(Error::Closed)?;
        let mut state=shared.lock().unwrap_or_else(PoisonError::into_inner);
        if state.pending.get(&self.stage)!=Some(&self.owner) { return Err(Error::Conflict); }
        if let Some(old)=state.records.get(&self.stage) {
            if old.owner==self.owner && old.id==Some(id) && old.identity.as_ref()==Some(&identity) {
                self.settled=true;return Ok(());
            }
            return Err(Error::Conflict);
        }
        state.records.insert(self.stage.clone(),Record {owner:self.owner.clone(),id:Some(id),identity:Some(identity),dispatched:false,#[cfg(test)] dispatch_checks:0,native:None,retiring:false,deferred:None});
        self.settled=true;Ok(())
    }
    pub(crate) fn quarantine(&mut self,identity:Option<StageIdentity>) {
        if let Some(shared)=self.state.upgrade() {
            shared.lock().unwrap_or_else(PoisonError::into_inner).records.entry(self.stage.clone())
                .or_insert_with(||Record {owner:self.owner.clone(),id:None,identity,dispatched:true,#[cfg(test)] dispatch_checks:0,native:None,retiring:false,deferred:None});
            self.settled=true;
        }
    }
    pub(crate) fn no_new_source(&mut self) { self.settled=true; }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Some(shared)=self.state.upgrade() {
            let mut state=shared.lock().unwrap_or_else(PoisonError::into_inner);
            if !self.settled {
                state.records.entry(self.stage.clone()).or_insert_with(||Record {
                    owner:self.owner.clone(),id:None,identity:None,dispatched:true,#[cfg(test)] dispatch_checks:0,native:None,retiring:false,deferred:None,
                });
            }
            if state.pending.get(&self.stage)==Some(&self.owner) { state.pending.remove(&self.stage); }
        }
    }
}

// One native selection from the live Core registry. Parsing DB metadata, an
// old Gate, a restored namespace or another transport cannot construct this.
pub(crate) struct SourceInput {
    barriers:OwnerBarriers,stage:String,owner:AccountStorageObservation,id:i64,identity:StageIdentity,
}
impl SourceInput {
    pub(crate) fn owner(&self) -> &AccountStorageObservation {&self.owner}
    pub(crate) fn identity(&self) -> &StageIdentity {&self.identity}
    pub(crate) fn id(&self) -> i64 {self.id}
    pub(crate) fn with_publication<R>(&self,publish:impl FnOnce()->R) -> Result<R,Error> {
        let state=self.barriers.0.lock().unwrap_or_else(PoisonError::into_inner);
        let matches=state.records.get(&self.stage).is_some_and(|record|record.dispatched && record.native.is_none() && !record.retiring
            && record.id==Some(self.id) && record.owner==self.owner && record.identity.as_ref()==Some(&self.identity));
        if state.stopped || self.owner.is_revoked()
            || state.closing.contains_key(self.owner.namespace()) || !matches {return Err(Error::Closed);}
        let result=publish();drop(state);Ok(result)
    }
}

// Original in-process native observation only. No Clone/serde/FD or public ctor.
pub(crate) struct NativeRetirement {
    barriers:OwnerBarriers,stage:String,owner:AccountStorageObservation,id:i64,identity:StageIdentity,
    native:Option<crate::outbox::NativeSourceObservation>,retryable:bool,
}
impl NativeRetirement {
    pub(crate) fn owner(&self)->&AccountStorageObservation {&self.owner}
    pub(crate) fn identity(&self)->&StageIdentity {&self.identity}
    pub(crate) fn id(&self)->i64 {self.id}
    pub(crate) fn native(&self)->Result<&crate::outbox::NativeSourceObservation,Error> {self.native.as_ref().ok_or(Error::Conflict)}
    pub(crate) fn current(&self)->bool {
        let state=self.barriers.0.lock().unwrap_or_else(PoisonError::into_inner);
        !state.stopped && !state.closing.contains_key(self.owner.namespace())
            && self.native.as_ref().is_some_and(|native|native.current() && native.matches_source(self.id,&self.identity,&self.owner))
            && state.records.get(&self.stage).is_some_and(|r|r.retiring && r.native.is_none()
                && r.id==Some(self.id) && r.owner==self.owner && r.identity.as_ref()==Some(&self.identity))
    }
    // A negative one-way boundary before possible intent commitment. It grants
    // neither physical permission nor success and can never be reset by a hint.
    pub(crate) fn intent_started(&mut self) {self.retryable=false;}
    pub(crate) fn defer(mut self,revision:Option<i64>)->Result<(),Error> {
        if !self.retryable || !self.current() {return Err(Error::Conflict);}
        let mut state=self.barriers.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.stopped || state.closing.contains_key(self.owner.namespace()) {return Err(Error::Closed);}
        let record=state.records.get_mut(&self.stage).ok_or(Error::Conflict)?;
        if !record.retiring || record.native.is_some() || record.id!=Some(self.id) || record.owner!=self.owner
            || record.identity.as_ref()!=Some(&self.identity) {return Err(Error::Conflict);}
        record.native=self.native.take();record.retiring=false;
        record.deferred=revision.map(|clock|(clock,std::time::Instant::now()+std::time::Duration::from_secs(300)));Ok(())
    }
    pub(crate) fn settle(&mut self,closed:&crate::managed_stage::source_retirement::files::ClosedSourceOutcome)->Result<(),Error> {
        let mut state=self.barriers.0.lock().unwrap_or_else(PoisonError::into_inner);
        let matches=closed.matches(&self.identity) && state.records.get(&self.stage).is_some_and(|r|r.retiring && r.native.is_none()
            && r.id==Some(self.id) && r.owner==self.owner && r.identity.as_ref()==Some(&self.identity));
        if !matches {state.stopped=true;return Err(Error::Conflict);}
        state.records.remove(&self.stage);self.native.take();self.retryable=false;Ok(())
    }
    // Drop keeps the original charged record denied; no automatic retry, fresh
    // observation factory or registry removal follows a lost owner/task.
}
