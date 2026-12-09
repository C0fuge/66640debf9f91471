//! Necessary live alias veto only. No complete reference/cleanup/closure grant.
use super::{StagePublisher, Error, Result, check_unadmitted, check_indexed_veto};
use crate::{managed_stage::{self as stage, PublicationIdentity, StageReadScope, fd}, runtime::AccountStorageBinding};
use std::{ffi::CString, fs::File, os::{fd::FromRawFd, unix::fs::MetadataExt}, sync::Arc};

// At most64 * (32+4096+128+4096+4096) loaded text bytes per callback,
// below1MiB including the fixed cursor/String/Vec overhead. No OFFSET/DISTINCT.
const PAGE: usize = 64;
type Cursor = [String; 4];
struct Reference { cursor:Cursor, path:String }
struct Page { revision:i64, entries:Vec<Reference> }

struct Pinned {
    dir:Arc<fd::Dir>, bytes:File, metadata:File,
    owner:AccountStorageBinding, expected:PublicationIdentity,
    // All actual descriptors and the owner lease drop before this scope.
    _readers:StageReadScope,
}
impl Pinned {
    fn open(owner:AccountStorageBinding,expected:PublicationIdentity)->Result<Self> {
        let readers=owner.stage_mutations()?.read_scope()?;
        Self::open_counted(owner,expected,readers)
    }
    fn open_counted(owner:AccountStorageBinding,expected:PublicationIdentity,readers:StageReadScope)->Result<Self> {
        let dir=stage::verify::open_stage(&owner,&expected.manifest().stage_id)?;
        let (manifest,metadata)=stage::verify::read_manifest_file(&dir)?;
        if manifest!=*expected.manifest()
            || PublicationIdentity::capture(&owner,&dir,&manifest)?!=expected {return Err(Error::StageChanged);}
        let bytes=fd::openat(dir.fd(),c"bytes",libc::O_PATH,0)?;
        let pinned=Self {dir,bytes,metadata,owner,expected,_readers:readers};
        pinned.check()?;Ok(pinned)
    }
    fn check(&self)->Result<()> {
        if self.owner.is_revoked() {return Err(Error::TargetChanged);}
        self.dir.bind(c"bytes",&self.bytes)?;
        self.dir.bind(c"manifest.json",&self.metadata)?;
        if fd::id(&self.bytes)?.mount!=self.dir.identity.mount
            || stage::manifest::Fingerprint::from(self.bytes.metadata()?)!=self.expected.manifest().fingerprint
            || stage::verify::read_manifest_file(&self.dir)?.0!=*self.expected.manifest()
            || PublicationIdentity::capture(&self.owner,&self.dir,self.expected.manifest())?!=self.expected {
            return Err(Error::StageChanged);
        }
        Ok(())
    }
}

// Real metadata-only O_PATH opens. Ordinary symlinks may resolve, magic links
// cannot. A cache miss or unavailable/nonregular target is an unknown veto.
fn target(path:&str)->Result<File> {
    // Ambiguity belongs to an external reference, not the verified Ready file.
    // Retain a retryable veto rather than marking the original stage corrupt.
    fd::parts(std::path::Path::new(path)).map_err(|_|Error::Busy)?;
    let path=CString::new(path).map_err(|_|Error::Busy)?;
    // SAFETY: reserved fields are zero, pointers live through the syscall.
    let mut how:libc::open_how=unsafe {std::mem::zeroed()};
    how.flags=(libc::O_PATH|libc::O_CLOEXEC) as u64;
    how.resolve=libc::RESOLVE_NO_MAGICLINKS|libc::RESOLVE_CACHED;
    let raw=unsafe {libc::syscall(libc::SYS_openat2,libc::AT_FDCWD,path.as_ptr(),&how,std::mem::size_of_val(&how))};
    if raw<0 {return Err(Error::Busy);}
    // SAFETY: the successful syscall transfers one new owned descriptor.
    let file=unsafe {File::from_raw_fd(raw as i32)};
    if !file.metadata().map_err(|_|Error::Busy)?.is_file() {return Err(Error::Busy);}
    Ok(file)
}

impl StagePublisher {
    #[cfg(test)]
    pub(crate) fn alias_checkpoint_for_test(&self,callback:super::AliasCheckpoint) {
        *self.alias_checkpoint.lock().unwrap_or_else(std::sync::PoisonError::into_inner)=Some(callback);
    }
    fn alias_at(&self,_phase:&str) {
        #[cfg(test)]
        {
            let callback=self.alias_checkpoint.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
            if let Some(callback)=callback {callback(_phase);}
        }
    }

    pub(super) async fn check_indexed_aliases(&self,owner:AccountStorageBinding,identity:PublicationIdentity)->Result<()> {
        let publisher=self.clone();
        self.jobs.run_scoped(move|work|publisher.alias_walk(owner,identity,&work)).await.map_err(|error|match error {
            crate::managed_sources::Error::Closed=>Error::Cancelled,
            crate::managed_sources::Error::Busy=>Error::Busy,
            _=>Error::Unknown,
        })?
    }
    fn alias_walk(&self,owner:AccountStorageBinding,identity:PublicationIdentity,
        work:&crate::managed_sources::BlockingWork<'_>)->Result<()> {
        // This actual owned worker reserves a FULL slot before the real metadata
        // writer. Its descriptors below close before that writer is released.
        let writer=self.proofs.reserve_exclusive(&self.jobs,work).map_err(proof_error)?;
        if self.jobs.stopped().is_cancelled() || !self.issuer.current(&owner.observation()) {
            return Err(Error::TargetChanged);
        }
        self.protection.check(&owner)?;
        let pinned=Pinned::open(owner,identity)?;
        self.alias_walk_pinned(&writer,pinned,false)
    }
    pub(in crate::managed_stage) fn check_aliases_excluded(&self,writer:&crate::runtime::ExclusiveProof<'_>,
        owner:AccountStorageBinding,identity:PublicationIdentity,excluded:&Arc<stage::readers::StageExclusion>)->Result<()> {
        let readers=owner.stage_mutations()?.catalog.read_excluded(excluded)?;
        self.alias_walk_pinned(writer,Pinned::open_counted(owner,identity,readers)?,true)
    }
    fn alias_walk_pinned(&self,writer:&crate::runtime::ExclusiveProof<'_>,pinned:Pinned,settled_album_disposal:bool)->Result<()> {
        self.alias_at("pinned");
        let mut revision=None;let mut cursor=None;
        loop {
            if self.jobs.stopped().is_cancelled() {return Err(Error::Cancelled);}
            if !self.issuer.current(&pinned.owner.observation()) {return Err(Error::TargetChanged);}
            pinned.check()?;
            let page=self.alias_page(writer,&pinned,revision,cursor.take(),settled_album_disposal)?;
            revision=Some(page.revision);
            if page.entries.is_empty() {break;}
            self.alias_at("page");
            for entry in page.entries {
                if self.jobs.stopped().is_cancelled() {return Err(Error::Cancelled);}
                let file=target(&entry.path)?;
                let observed=file.metadata().map_err(|_|Error::Busy)?;
                let original=pinned.bytes.metadata()?;
                if (observed.dev(),observed.ino())==(original.dev(),original.ino()) {return Err(Error::Busy);}
                self.alias_at("probe");
                let current=target(&entry.path)?;
                let current=current.metadata().map_err(|_|Error::Busy)?;
                if (current.dev(),current.ino())!=(observed.dev(),observed.ino()) {return Err(Error::Busy);}
                // First handle remains held until the actual current-name check.
                drop(file);
                cursor=Some(entry.cursor);
            }
        }
        pinned.check()?;
        if self.jobs.stopped().is_cancelled() || !self.issuer.current(&pinned.owner.observation()) {
            return Err(Error::TargetChanged);
        }
        // No result is cached/persisted as outside, complete, closed or safe.
        Ok(())
    }
    fn alias_page(&self,writer:&crate::runtime::ExclusiveProof<'_>,pinned:&Pinned,
        revision:Option<i64>,cursor:Option<Cursor>,settled_album_disposal:bool)->Result<Page> {
        let observed=pinned.owner.observation();let identity=pinned.expected.clone();
        let issuer=self.issuer.clone();let stopped=self.jobs.stopped();
        writer.with_transaction(move|scope|->Result<Page> {
            let tx=scope.transaction();
            check_unadmitted(tx,&issuer,&observed,&stopped,&identity,settled_album_disposal)?;
            check_indexed_veto(tx,&identity)?;
            let current:i64=tx.query_row("SELECT revision FROM managed_ref_clock WHERE singleton=1",[],|r|r.get(0))
                .map_err(|_|Error::Storage)?;
            if current<0 || revision.is_some_and(|expected|expected!=current) {return Err(Error::Busy);}
            // CASE before loading into Rust also bounds deliberately malformed
            // rows. The exact composite PK cursor permits index range seeking.
            let fields=[("consumer_kind",32),("consumer_key",4096),("column_name",128),("slot",4096),("path",4096)]
                .map(|(name,limit)|format!("CASE WHEN length(CAST({name} AS BLOB)) BETWEEN 1 AND {limit} THEN {name} END"))
                .join(",");
            let filter=if cursor.is_some() {"WHERE (consumer_kind,consumer_key,column_name,slot)>(?1,?2,?3,?4)"} else {""};
            let sql=format!("SELECT {fields} FROM managed_ref {filter} ORDER BY consumer_kind,consumer_key,column_name,slot LIMIT {PAGE}");
            let mut statement=tx.prepare_cached(&sql).map_err(|_|Error::Storage)?;
            let params:Vec<&dyn rusqlite::ToSql>=cursor.as_ref().map(|key|key.iter().map(|v|v as &dyn rusqlite::ToSql).collect()).unwrap_or_default();
            let mut rows=statement.query(params.as_slice()).map_err(|_|Error::Storage)?;
            let mut entries=Vec::new();
            while let Some(row)=rows.next().map_err(|_|Error::Storage)? {
                let value=|index|->Result<String> {row.get::<_,Option<String>>(index).map_err(|_|Error::Busy)?.ok_or(Error::Busy)};
                entries.push(Reference {cursor:[value(0)?,value(1)?,value(2)?,value(3)?],path:value(4)?});
            }
            Ok(Page {revision:current,entries})
        }).map_err(proof_error)?
    }
}

pub(super) fn proof_error(error:super::ManagedProofError)->Error {match error {
    super::ManagedProofError::Busy=>Error::Busy,
    super::ManagedProofError::Closed=>Error::Cancelled,
    super::ManagedProofError::DurabilityUnavailable|super::ManagedProofError::Database(_)
        |super::ManagedProofError::ActiveTransaction=>Error::Storage,
    _=>Error::Unknown,
}}
