//! Exact old-metadata settlement from actual FD drop + actual reader quiescence.
use super::*;
use crate::managed_stage::{phase_metadata::OwnedPhaseClose,readers::ClosedReadCohort};
const FACTS:usize=512;
const BYTES:usize=1_048_576;
struct Entry {fact:OwnedPhaseClose,origin:origins::Observation,weight:usize}
#[derive(Default)]
pub(super) struct History {entries:BTreeMap<Inode,Vec<Entry>>,count:usize,bytes:usize}
impl History {
    pub(super) fn pending(&self,inode:Inode)->bool {self.entries.contains_key(&inode)}
    pub(super) fn any_pending(&self)->bool {!self.entries.is_empty()}
}
struct ClosedPhaseMetadata {entries:Vec<Entry>,_cohorts:Vec<ClosedReadCohort>}
impl ClosedPhaseMetadata {
    fn from_actual(entries:Vec<Entry>)->std::result::Result<Self,Vec<Entry>> {
        let Some(cohorts)=entries.iter().map(|entry|entry.fact.closed()).collect::<Option<Vec<_>>>() else {return Err(entries);};
        Ok(Self {entries,_cohorts:cohorts})
    }
}
impl PrivateByteCatalog {
    pub(in crate::managed_stage) fn observe_phase_close(&self,fact:OwnedPhaseClose)->Result<()> {
        // Photo has no metadata-negative retirement authority. Actual old FDs
        // have closed, but their observed private inode origins stay retained.
        if fact.is_group_photo() {return Ok(());}
        let namespace=*fact.namespace();let id=fact.metadata();
        let inode=Inode {dev:id.dev,ino:id.ino};
        let key=StageKey {account:fact.account_folder().to_vec(),stage:fact.stage().as_bytes().to_vec()};
        let mut state=self.lock();
        if state.closed || state.poisoned {return Err(Error::Cancelled);}
        let Some(expected)=state.origins.get(&inode).cloned() else {return Ok(());};
        let origin=origins::Observation::At(Box::new(origins::Location {namespace,key,name:b"manifest.json".to_vec(),file:id}));
        let own=expected==origin;
        let chained=state.phases.entries.get(&inode).is_some_and(|entries|entries.iter().any(|entry|entry.origin==expected));
        if !own && !chained {return Err(Error::Integrity);}
        let weight=fact.weight()?;
        if state.phases.count>=FACTS || state.phases.bytes.checked_add(weight).is_none_or(|n|n>BYTES) {
            state.poisoned=true;state.complete=false;return Err(Error::Busy);
        }
        state.phases.entries.entry(inode).or_default().push(Entry {fact,origin,weight});
        state.phases.count+=1;state.phases.bytes+=weight;Ok(())
    }
}
pub(super) fn settle(state:&mut State,scanned:&super::scan::Scan) {
    let pending=std::mem::take(&mut state.phases.entries);
    for (inode,entries) in pending {
        let closed=match ClosedPhaseMetadata::from_actual(entries) {Ok(closed)=>closed,Err(entries)=>{
            state.phases.entries.insert(inode,entries);continue;
        }};
        let original=state.origins.get(&inode).cloned();
        if original.as_ref().is_some_and(|origin|!closed.entries.iter().any(|entry|&entry.origin==origin))
            || matches!(scanned.origins.get(&inode),Some(origins::Observation::Ambiguous)) {
            state.phases.entries.insert(inode,closed.entries);continue;
        }
        if let Some(original)=original {
            // Only the actual joined close outcome can forget the exact old
            // origin. A currently named reused inode remains a private negative.
            if !state.origins.settle_exact(inode,&original) {state.poisoned=true;continue;}
            if let Some(current)=scanned.origins.get(&inode) {
                if state.origins.record(inode,Some(current.clone())) {state.poisoned=true;}
                state.inodes.insert(inode);
            } else {state.inodes.remove(&inode);}
        }
        for entry in closed.entries {state.phases.count-=1;state.phases.bytes-=entry.weight;}
        state.complete=false;
    }
}
