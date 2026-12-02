//! Exact settlement is available only with the actual consuming FD-close outcome.
use super::{PrivateByteCatalog,Inode,StageKey,StageKind,LegacyCandidate,CatalogMutation,origins::{Location,Observation}};
use crate::managed_stage::{Error,Result,VerifiedStageBinding,fd,retirement::files::{Footprint,ClosedReadyOutcome}};
use std::{fs::File,os::unix::ffi::OsStrExt,sync::Arc};

pub(in crate::managed_stage) struct CatalogRetirement {
    catalog:Arc<PrivateByteCatalog>,footprint:Footprint,key:StageKey,candidate:LegacyCandidate,
    originals:[(Inode,Observation);2],epoch:u64,_mutation:CatalogMutation,
}
impl PrivateByteCatalog {
    pub(in crate::managed_stage) fn prepare_discard(self:&Arc<Self>,proof:&VerifiedStageBinding,metadata:&File)->Result<CatalogRetirement> {
        self.prepare(proof,metadata,StageKind::Ready)
    }
    pub(in crate::managed_stage) fn prepare_source(self:&Arc<Self>,proof:&VerifiedStageBinding,metadata:&File)->Result<CatalogRetirement> {
        if proof.manifest().is_group_photo() {return Err(Error::Integrity);}
        self.prepare(proof,metadata,StageKind::Consumed)
    }
    fn prepare(self:&Arc<Self>,proof:&VerifiedStageBinding,metadata:&File,kind:StageKind)->Result<CatalogRetirement> {
        proof.recheck_ready()?;proof.dir.bind(c"manifest.json",metadata)?;
        let mut chain=proof.dir.ancestry_identity().into_iter().take(5).map(|(_,id)|id).collect::<Vec<_>>();
        if chain.len()!=5 {return Err(Error::Integrity);}chain.reverse();
        let namespace=chain.try_into().map_err(|_|Error::Integrity)?;
        let footprint=Footprint {namespace,byte:fd::id(&proof.bytes)?,metadata:fd::id(metadata)?,manifest:proof.manifest().clone()};
        let account=proof.owner.observation().namespace().file_name().ok_or(Error::Integrity)?.as_bytes().to_vec();
        let key=StageKey {account,stage:footprint.manifest.stage_id.as_bytes().to_vec()};
        let originals=[(b"bytes".as_slice(),footprint.byte),(b"manifest.json".as_slice(),footprint.metadata)]
            .map(|(name,file)|(Inode {dev:file.dev,ino:file.ino},Observation::At(Box::new(Location {
                namespace:footprint.namespace,key:key.clone(),name:name.to_vec(),file,
            }))));
        let mut state=self.lock();
        if state.closed || state.poisoned || !state.complete || state.active!=0 {return Err(Error::Busy);}
        if state.root!=Some(Inode {dev:footprint.namespace[0].dev,ino:footprint.namespace[0].ino}) {return Err(Error::StageChanged);}
        for (inode,origin) in &originals {
            if !state.inodes.contains(inode) || state.origins.get(inode)!=Some(origin) {return Err(Error::Busy);}
        }
        if state.origins.for_stage(&key).count()!=2 {return Err(Error::Busy);}
        let candidate=state.stages.get(&key).ok_or(Error::Busy)?.clone();
        if candidate.directory!=Some(Inode {dev:footprint.namespace[4].dev,ino:footprint.namespace[4].ino})
            || candidate.kind!=kind || candidate.scope.as_ref()!=Some(&footprint.manifest.scope)
            || candidate.client.as_ref()!=Some(&footprint.manifest.client_id) {return Err(Error::Busy);}
        // Actual eligibility and its mutation reservation share this one lock.
        let epoch=state.advance()?;state.active+=1;
        Ok(CatalogRetirement {catalog:self.clone(),footprint,key,candidate,originals,epoch,
            _mutation:CatalogMutation {catalog:self.clone(),counted:true}})
    }
}
impl CatalogRetirement {
    pub(in crate::managed_stage) fn settle(self,closed:&ClosedReadyOutcome)->Result<()> {
        self.settle_footprint(closed.footprint())
    }
    pub(in crate::managed_stage) fn settle_source(self,closed:&crate::managed_stage::source_retirement::files::ClosedSourceOutcome)->Result<()> {
        self.settle_footprint(closed.footprint())
    }
    fn settle_footprint(self,footprint:&Footprint)->Result<()> {
        if footprint!=&self.footprint {return Err(Error::StageChanged);}
        let mut state=self.catalog.lock();
        if state.closed || state.poisoned || state.epoch!=self.epoch || state.active!=1
            || state.stages.get(&self.key)!=Some(&self.candidate)
            || state.origins.for_stage(&self.key).count()!=2
            || self.originals.iter().any(|(inode,origin)|!state.inodes.contains(inode) || state.origins.get(inode)!=Some(origin))
        {return Err(Error::Busy);}
        // Metadata-only exact removal cannot be invoked with a list of keys or
        // parsed receipts. Unknown/ambiguous origins of other resources survive.
        for (inode,origin) in &self.originals {
            if !state.origins.settle_exact(*inode,origin) {return Err(Error::Integrity);}
            state.inodes.remove(inode);
        }
        state.stages.remove(&self.key);
        // No completeness publication: Drop invalidates, and a genuine scan earns it.
        drop(state);Ok(())
    }
}
