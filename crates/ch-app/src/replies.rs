//! App-local handles for original History owners, without leases or persisted tokens.
use crate::wire::{Failure,Result};
use ch_core::runtime::AccountStorageObservation;
use serde::{Deserialize,Serialize};
use std::{collections::BTreeMap,sync::Mutex};
#[cfg(target_os = "linux")]
use std::collections::HashMap;

#[derive(Clone,Deserialize,Serialize,PartialEq)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub(crate) struct OwnerContext {
    pub account_id:String,
    session_id:String,
    context_token:String,
}
#[derive(Clone,Deserialize,Serialize,PartialEq)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub(crate) struct Selection {
    pub message_id:String,
    pub row_key:String,
    pub owner_context:OwnerContext,
}
impl Selection {
    pub(crate) fn bounded(&self)->bool {self.owner_context.session_id.len()<=4096&&self.owner_context.context_token.len()<=4096}
}
struct Entry {owner:AccountStorageObservation,token:String}
#[derive(Default)]
struct Store {
    session:Option<String>,
    entries:BTreeMap<String,Entry>,
    closed:bool,
    #[cfg(target_os = "linux")]
    read_anchors: HashMap<ch_core::history::ChatKey, ReadAnchor>,
}
#[cfg(target_os = "linux")]
struct ReadAnchor {
    selection: Selection,
    observed: ch_core::runtime::ReadObservation,
}
#[derive(Default)]
pub(crate) struct Contexts(Mutex<Store>);
fn token()->Option<String> {
    let mut bytes=[0u8;16];getrandom::fill(&mut bytes).ok()?;
    Some(bytes.iter().map(|byte|format!("{byte:02x}")).collect())
}
impl Contexts {
    pub(crate) fn invalidate_account(&self,account:&str) {
        let mut store=self.0.lock().unwrap_or_else(|e|e.into_inner());
        store.entries.remove(account);
        #[cfg(target_os = "linux")]
        store.read_anchors.retain(|thread, _| thread.account_id != account);
    }
    pub(crate) fn close(&self) {
        let mut store=self.0.lock().unwrap_or_else(|e|e.into_inner());
        store.closed=true;store.entries.clear();
        #[cfg(target_os = "linux")]
        store.read_anchors.clear();
    }
    pub(crate) fn register(&self,owner:AccountStorageObservation)->Option<OwnerContext> {
        let mut store=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if store.closed || owner.is_revoked() {return None;}
        store.entries.retain(|_,entry|!entry.owner.is_revoked());
        if store.session.is_none() {store.session=token();}
        let session_id=store.session.clone()?;let account_id=owner.owner().account_id.clone();
        if let Some(entry)=store.entries.get(&account_id) {
            if entry.owner!=owner {return None;}
        } else {
            if store.entries.len()>=128 {return None;}
            store.entries.insert(account_id.clone(),Entry {owner,token:token()?});
        }
        let entry=store.entries.get(&account_id)?;
        if entry.owner.is_revoked() {return None;}
        Some(OwnerContext {account_id,session_id,context_token:entry.token.clone()})
    }
    #[cfg(target_os = "linux")]
    pub(crate) fn remember_read_anchor(
        &self,
        thread: ch_core::history::ChatKey,
        mut selection: Selection,
        observed: ch_core::runtime::ReadObservation,
    ) -> Option<Selection> {
        let mut store = self.0.lock().unwrap_or_else(|e| e.into_inner());
        Self::resolve_in(&mut store, &thread.account_id, &selection).ok()?;
        selection.owner_context.context_token = token()?;
        if store.read_anchors.len() == 256 && !store.read_anchors.contains_key(&thread)
            && let Some(old) = store.read_anchors.keys().next().cloned()
        {
            store.read_anchors.remove(&old);
        }
        store.read_anchors.insert(thread, ReadAnchor { selection: selection.clone(), observed });
        Some(selection)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn take_read_anchor(
        &self,
        thread: &ch_core::history::ChatKey,
        selection: &Selection,
    ) -> Result<ch_core::runtime::ReadObservation> {
        if !selection.bounded() || !Self::valid_selection(&thread.account_id, selection) {
            return Err(Failure::Invalid);
        }
        let mut store = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if store.read_anchors.get(thread).is_none_or(|anchor| anchor.selection != *selection) {
            return Err(Failure::Conflict);
        }
        store.read_anchors.remove(thread).map(|anchor| anchor.observed).ok_or(Failure::Conflict)
    }

    pub(crate) fn resolve(&self,account:&str,selection:&Selection)->Result<AccountStorageObservation> {
        let mut store=self.0.lock().unwrap_or_else(|e|e.into_inner());
        Self::resolve_in(&mut store, account, selection)
    }

    fn valid_selection(account: &str, selection: &Selection) -> bool {
        selection.owner_context.account_id == account
            && ch_protocol::common::is_valid_id(&selection.message_id)
            && !selection.message_id.starts_with("local:")
            && selection.row_key.parse::<i64>().ok()
                .is_some_and(|n| n > 0 && n.to_string() == selection.row_key)
    }

    fn resolve_in(store: &mut Store, account: &str, selection: &Selection) -> Result<AccountStorageObservation> {
        if !Self::valid_selection(account, selection) {return Err(Failure::Invalid);}
        store.entries.retain(|_,entry|!entry.owner.is_revoked());
        if store.closed {return Err(Failure::Unavailable);}
        // A stale selection is a definite pre-admission conflict. Preserve an
        // editable draft rather than misclassifying it as an unknown send.
        if store.session.as_deref()!=Some(&selection.owner_context.session_id) {return Err(Failure::Conflict);}
        let entry=store.entries.get(account).filter(|entry|entry.token==selection.owner_context.context_token)
            .ok_or(Failure::Conflict)?;
        if entry.owner.is_revoked() {return Err(Failure::Conflict);}
        Ok(entry.owner.clone())
    }
}
