//! Native metadata provenance only. No byte, filesystem or producer-closure grant.
use super::{AccountInfo, StateChange};
use crate::runtime::LogicalOwnerObservation;
use std::sync::Arc;

#[derive(Clone)]
struct AccountData { info: AccountInfo, origin: LogicalOwnerObservation, _actual:Option<Arc<dyn Send+Sync>> }
impl std::fmt::Debug for AccountData {fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {f.debug_struct("AccountData").field("info",&self.info).field("origin",&self.origin).finish_non_exhaustive()}}

#[derive(Clone, Debug)]
pub(crate) struct OwnedAccountSnapshot(Arc<AccountData>);
impl OwnedAccountSnapshot {
    pub(super) fn new(info: AccountInfo, origin: LogicalOwnerObservation) -> Self {Self(Arc::new(AccountData { info,origin,_actual:None }))}
    pub(super) fn queued(info:AccountInfo,origin:LogicalOwnerObservation)->Self {let actual=origin.retain_snapshot_work();Self(Arc::new(AccountData {info,origin,_actual:actual}))}
    pub(crate) fn info(&self) -> &AccountInfo { &self.0.info }
    pub(crate) fn origin(&self) -> &LogicalOwnerObservation { &self.0.origin }
    pub(crate) fn into_parts(self) -> (AccountInfo, LogicalOwnerObservation) {
        match Arc::try_unwrap(self.0) {
            Ok(data) => (data.info, data.origin),
            Err(data) => (data.info.clone(), data.origin.clone()),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum OwnedStateChange { Account(OwnedAccountSnapshot), Other(Box<StateChange>) }
