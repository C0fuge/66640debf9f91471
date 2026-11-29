//! Consumed Source FD typestates. Native observation and actual FULL intent precede physical mutation.
use super::super::{Error,Result,VerifiedStageBinding,fd::{self,Dir},
    manifest::{Fingerprint,Phase},verify};
use std::{ffi::CString,fs::File,io::{Seek,SeekFrom,Write},os::unix::fs::MetadataExt,sync::Arc};

pub(super) struct Consumed;
pub(super) struct Marked;
pub(super) struct BytesAbsent;
pub(super) struct Removed;

use super::super::retirement::files::Footprint;

pub(super) struct Files<S> {
    proof:VerifiedStageBinding, metadata:File, writer:File, parent:Arc<Dir>,name:CString,
    footprint:Footprint,unlinked:Option<Fingerprint>,metadata_unlinked:Option<Fingerprint>,
    state:std::marker::PhantomData<S>,
}
impl Files<Consumed> {
    pub(super) fn open(proof:VerifiedStageBinding,original:&crate::managed_sources::NativeRetirement)->Result<Self> {
        proof.recheck_ready()?;
        if !original.current() || !matches!(proof.manifest().phase,Phase::Consumed(_))
            || super::super::StageIdentity::capture(&proof)?!=*original.identity()
            || proof.owner.observation()!=*original.owner() {return Err(Error::TargetChanged);}
        let (manifest,metadata)=verify::read_manifest_file(&proof.dir)?;
        if manifest!=*proof.manifest() {return Err(Error::StageChanged);}
        let writer=fd::openat(proof.dir.fd(),c"manifest.json",libc::O_RDWR,0)?;
        proof.dir.bind(c"manifest.json",&metadata)?;
        proof.dir.bind(c"manifest.json",&writer)?;
        if fd::id(&writer)?!=fd::id(&metadata)? {return Err(Error::StageChanged);}
        let (parent,name)=proof.dir.parent_anchor()?;
        let mut chain=proof.dir.ancestry_identity().into_iter().take(5).map(|(_,id)|id).collect::<Vec<_>>();
        if chain.len()!=5 {return Err(Error::Integrity);}chain.reverse();
        let namespace=chain.try_into().map_err(|_|Error::Integrity)?;
        let footprint=Footprint {namespace,byte:fd::id(&proof.bytes)?,metadata:fd::id(&metadata)?,manifest};
        Ok(Self {proof,metadata,writer,parent,name,footprint,unlinked:None,metadata_unlinked:None,state:std::marker::PhantomData})
    }
    pub(super) fn proof(&self)->&VerifiedStageBinding {&self.proof}
    pub(super) fn metadata(&self)->&File {&self.metadata}
    pub(super) fn mark(mut self,journal:&super::journal::Journal,mut live:impl FnMut(&str)->Result<()>)->Result<Files<Marked>> {
        self.proof.recheck_ready()?;self.bound_metadata()?;
        journal.require_original(&self.proof)?;live("before_mark")?;
        let mut discarded=self.footprint.manifest.clone();discarded.phase=Phase::Discarded;
        let json=serde_json::to_vec(&discarded).map_err(|_|Error::Integrity)?;
        self.writer.seek(SeekFrom::Start(0))?;live("before_manifest_truncate")?;self.writer.set_len(0)?;
        live("before_manifest_write")?;self.writer.write_all(&json)?;self.writer.flush()?;
        live("before_manifest_sync")?;self.writer.sync_all()?;
        live("before_marked_directory_sync")?;self.proof.dir.file.sync_all()?;self.bound_metadata()?;
        if verify::read_manifest_file(&self.proof.dir)?.0!=discarded {return Err(Error::StageChanged);}
        self.proof.check_bytes()?;live("marked")?;
        Ok(self.next())
    }
}
impl<S> Files<S> {
    fn next<T>(self)->Files<T> {
        Files {proof:self.proof,metadata:self.metadata,writer:self.writer,parent:self.parent,name:self.name,
            footprint:self.footprint,unlinked:self.unlinked,metadata_unlinked:self.metadata_unlinked,state:std::marker::PhantomData}
    }
    fn bound_metadata(&self)->Result<()> {
        self.proof.dir.bind(c"manifest.json",&self.metadata)?;
        self.proof.dir.bind(c"manifest.json",&self.writer)?;
        if fd::id(&self.metadata)?!=self.footprint.metadata || fd::id(&self.writer)?!=self.footprint.metadata {
            return Err(Error::StageChanged);
        }
        let m=self.metadata.metadata()?;
        if !m.is_file() || m.uid()!=fd::uid() || m.mode()&0o7777!=0o600 || m.nlink()!=1 {
            return Err(Error::StageChanged);
        }
        Ok(())
    }
    fn check_unlinked_bytes(&self)->Result<()> {
        let current=Fingerprint::from(self.proof.bytes.metadata()?);
        if fd::id(&self.proof.bytes)?!=self.footprint.byte
            || !current.same_unlinked_contents(&self.footprint.manifest.fingerprint)
            || self.unlinked.as_ref()!=Some(&current) {return Err(Error::StageChanged);}
        Ok(())
    }
    fn discarded(&self)->Result<()> {
        let mut expected=self.footprint.manifest.clone();expected.phase=Phase::Discarded;
        self.bound_metadata()?;
        if verify::read_manifest_file(&self.proof.dir)?.0!=expected {return Err(Error::StageChanged);}
        Ok(())
    }
}
impl Files<Marked> {
    pub(super) fn unlink_bytes(mut self,mut live:impl FnMut(&str)->Result<()>)->Result<Files<BytesAbsent>> {
        self.discarded()?;self.proof.check_bytes()?;live("before_bytes_unlink")?;
        fd::unlink(&self.proof.dir,c"bytes",self.footprint.byte,false)?;
        let unlinked=Fingerprint::from(self.proof.bytes.metadata()?);
        if !unlinked.same_unlinked_contents(&self.footprint.manifest.fingerprint) {return Err(Error::StageChanged);}
        self.unlinked=Some(unlinked);
        absent(&self.proof.dir,c"bytes")?;live("before_bytes_directory_sync")?;self.proof.dir.file.sync_all()?;
        self.check_unlinked_bytes()?;self.discarded()?;live("bytes_absent")?;
        Ok(self.next())
    }
}
impl Files<BytesAbsent> {
    pub(super) fn remove(mut self,mut live:impl FnMut(&str)->Result<()>)->Result<Files<Removed>> {
        self.check_unlinked_bytes()?;absent(&self.proof.dir,c"bytes")?;self.discarded()?;
        live("before_metadata_unlink")?;
        fd::unlink(&self.proof.dir,c"manifest.json",self.footprint.metadata,false)?;
        let m=self.metadata.metadata()?;
        if m.nlink()!=0 || fd::id(&self.metadata)?!=self.footprint.metadata {return Err(Error::StageChanged);}
        self.metadata_unlinked=Some(Fingerprint::from(m));
        absent(&self.proof.dir,c"manifest.json")?;live("before_metadata_directory_sync")?;self.proof.dir.file.sync_all()?;
        self.check_unlinked_bytes()?;live("before_stage_unlink")?;
        // Check the original anchor immediately before removing its name.
        fd::unlink(&self.parent,&self.name,self.footprint.namespace[4],true)?;
        live("before_parent_sync")?;self.parent.file.sync_all()?;self.removed()?;live("removed")?;
        Ok(self.next())
    }
}
impl<S> Files<S> {
    fn removed(&self)->Result<()> {
        self.check_unlinked_bytes()?;
        if self.metadata_unlinked.as_ref()!=Some(&Fingerprint::from(self.metadata.metadata()?))
            || self.metadata_unlinked.as_ref()!=Some(&Fingerprint::from(self.writer.metadata()?))
            || fd::id(&self.metadata)?!=self.footprint.metadata || fd::id(&self.writer)?!=self.footprint.metadata
            || self.metadata.metadata()?.nlink()!=0
            || self.proof.dir.file.metadata()?.nlink()!=0 || fd::id(&self.proof.dir.file)?!=self.footprint.namespace[4]
        {return Err(Error::StageChanged);}
        self.parent.check()?;absent(&self.parent,&self.name)
    }
}
impl Files<Removed> {
    pub(super) fn close(self,mut live:impl FnMut(&str)->Result<()>)->Result<ClosedSourceOutcome> {
        self.removed()?;live("before_close")?;
        let Self {proof,metadata,writer,parent,name,footprint,..}=self;
        // Both metadata opens, protected bytes, stage directory/flock and their
        // real accounted scope are gone before the consuming outcome is formed.
        drop(writer);drop(metadata);let readers=proof.close_source_descriptors();
        let closed=ClosedSourceOutcome {footprint,parent,name,_readers:readers};
        closed.check_absent()?;live("closed")?;Ok(closed)
    }
}

pub(crate) struct ClosedSourceOutcome {footprint:Footprint,parent:Arc<Dir>,name:CString,_readers:super::super::StageReadScope}
impl ClosedSourceOutcome {
    pub(in crate::managed_stage) fn footprint(&self)->&Footprint {&self.footprint}
    pub(crate) fn matches(&self,identity:&super::super::StageIdentity)->bool {identity.matches_closed_source(&self.footprint)}
    pub(super) fn check_absent(&self)->Result<()> {self.parent.check()?;absent(&self.parent,&self.name)}
}
fn absent(dir:&Dir,name:&std::ffi::CStr)->Result<()> {
    dir.check()?;
    match fd::named(dir,name) {
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{dir.check()?;Ok(())},
        _=>Err(Error::StageChanged),
    }
}
