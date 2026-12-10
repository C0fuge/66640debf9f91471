use super::{Error, MAX_BYTES, Result, fd::{self, Dir, Policy}, manifest::{Fingerprint, Format, Manifest, Phase, hex}};
use crate::runtime::AccountStorageBinding;
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, os::{fd::BorrowedFd, unix::{ffi::OsStrExt, fs::MetadataExt}}, sync::Arc};

const MANIFEST_CAP: u64 = 64 * 1024;

/// Independently verified, bounded-lifetime stage authority. Not serializable or Clone.
/// A source registry must retain metadata, never this value or its byte descriptor.
///
/// ```compile_fail
/// use ch_core::managed_stage::VerifiedStageBinding;
/// fn duplicate(v: &VerifiedStageBinding) -> VerifiedStageBinding { v.clone() }
/// ```
pub struct VerifiedStageBinding {
    pub(super) dir: Arc<Dir>,
    pub(super) manifest: Manifest,
    pub(super) bytes: File,
    _stage_lock: File,
    pub(super) owner: AccountStorageBinding,
    // Declared last so actual files/dirs/leases drop before accounting releases.
    _readers:super::StageReadScope,
}

impl VerifiedStageBinding {
    // Actual consuming close for Source's remaining parent anchors. The
    // original exclusion/kernel scope outlives all payload and stage opens.
    pub(super) fn close_source_descriptors(self)->super::StageReadScope {
        let Self {dir,manifest:_,bytes,_stage_lock,owner,_readers}=self;
        drop(bytes);drop(_stage_lock);drop(dir);drop(owner);_readers
    }
    pub(super) fn phase_cohort(&self)->Option<super::readers::ReadCohort> {self._readers.cohort()}
    /// Verify a Ready stage derived solely from an Accounts-issued storage binding.
    /// This is not a local-admission, dispatch-settlement or unlink certificate.
    pub fn verify_ready(
        owner: &AccountStorageBinding,
        stage_id: &str,
        limit: u64,
        checkpoint: impl FnMut(u64) -> Result<()>,
    ) -> Result<Self> {
        let proof=Self::verify_stage(owner,stage_id,limit,None,Some(false),checkpoint)?;
        if proof.manifest.is_group_photo() {return Err(Error::Integrity);}Ok(proof)
    }

    pub(crate) fn check_retained(owner:&AccountStorageBinding,expected:&super::StageIdentity,
        checkpoint:impl FnMut(u64)->Result<()>) -> Result<()> {
        // Photo recovery is negative-only; this existing SendFile seam must not
        // open a photo source from persisted identity.
        if expected.manifest().is_group_photo() {return Err(Error::Integrity);}
        // No reader/guard/flock escapes this bounded synchronous verification.
        Self::verify_stage(owner,&expected.manifest().stage_id,MAX_BYTES,Some(expected),Some(false),checkpoint).map(drop)
    }

    pub(super) fn verify_stage(owner:&AccountStorageBinding,stage_id:&str,limit:u64,
        expected:Option<&super::StageIdentity>,photo:Option<bool>,checkpoint:impl FnMut(u64)->Result<()>) -> Result<Self> {
        let readers=owner.stage_mutations()?.read_scope()?;
        Self::verify_counted(owner,stage_id,limit,expected,photo,readers,checkpoint)
    }

    pub(super) fn verify_ready_excluded(owner:&AccountStorageBinding,stage_id:&str,
        excluded:&Arc<super::readers::StageExclusion>,checkpoint:impl FnMut(u64)->Result<()>)->Result<Self> {
        let readers=owner.stage_mutations()?.catalog.read_excluded(excluded)?;
        Self::verify_counted(owner,stage_id,MAX_BYTES,None,None,readers,checkpoint)
    }

    pub(super) fn verify_source_excluded(owner:&AccountStorageBinding,expected:&super::StageIdentity,
        excluded:&Arc<super::readers::StageExclusion>,checkpoint:impl FnMut(u64)->Result<()>)->Result<Self> {
        if expected.manifest().is_group_photo() {return Err(Error::Integrity);}
        let readers=owner.stage_mutations()?.catalog.read_excluded(excluded)?;
        let proof=Self::verify_counted(owner,&expected.manifest().stage_id,MAX_BYTES,Some(expected),Some(false),readers,checkpoint)?;
        if !matches!(proof.manifest.phase,Phase::Consumed(_)) {return Err(Error::Integrity);}Ok(proof)
    }
    fn verify_counted(owner:&AccountStorageBinding,stage_id:&str,limit:u64,
        expected:Option<&super::StageIdentity>,photo:Option<bool>,readers:super::StageReadScope,
        checkpoint:impl FnMut(u64)->Result<()>)->Result<Self> {
        if owner.is_revoked() { return Err(Error::TargetChanged); }
        if !hex(stage_id, 32) { return Err(Error::Integrity); }
        let dir = open_stage(owner, stage_id)?;
        let stage_lock = dir.lock()?;
        let manifest = read_manifest(&dir)?;
        // Purpose mismatch is rejected from metadata before any payload FD/read.
        if photo.is_some_and(|expected|expected!=manifest.is_group_photo()) {return Err(Error::Integrity);}
        let row = owner.owner();
        let phase_matches=if expected.is_some() {matches!(manifest.phase,Phase::Claimed(_)|Phase::Consumed(_)|Phase::PhotoClaimed(_)|Phase::PhotoConsumed(_))}
            else {manifest.phase==Phase::Ready};
        if manifest.stage_id != stage_id || manifest.scope.account != row.account_id
            || manifest.scope.plugin != row.plugin_id || manifest.scope.account_created != row.created_at
            || !phase_matches
        { return Err(Error::Integrity); }
        if manifest.size > limit.min(MAX_BYTES) { return Err(Error::TooLarge); }
        check_layout(&dir)?;
        let probe = fd::openat(dir.fd(), c"bytes", libc::O_PATH, 0)?;
        check_bytes(&dir, &manifest, &probe)?;
        let bytes = fd::openat(dir.fd(), c"bytes", libc::O_RDONLY, 0)?;
        check_bytes(&dir, &manifest, &bytes)?;
        let proof = Self { dir, manifest, bytes, _stage_lock: stage_lock,
            owner: owner.retain_binding(),_readers:readers };
        if let Some(expected)=expected
            && super::StageIdentity::capture(&proof)?!=*expected { return Err(Error::StageChanged); }
        proof.recheck_ready()?;
        proof.check_contents(checkpoint)?;
        proof.recheck_ready()?;
        Ok(proof)
    }

    // Shared actual byte scan. Missing-manifest recovery uses exactly the same
    // hash/format/EOF and held-inode checks as ordinary Ready verification.
    fn check_contents(&self,mut checkpoint:impl FnMut(u64)->Result<()>)->Result<()> {
        checkpoint(0)?;
        let mut hash = Sha256::new();
        let mut prefix = Vec::with_capacity(Format::PREFIX_BYTES);
        let mut buf = [0u8; 64 * 1024];
        let mut count = 0;
        use std::os::unix::fs::FileExt;
        let mut photo=if self.manifest.is_group_photo() {Vec::with_capacity(self.manifest.size as usize)} else {Vec::new()};
        while count < self.manifest.size {
            let size = (self.manifest.size - count).min(buf.len() as u64) as usize;
            let n = self.bytes.read_at(&mut buf[..size],count)?;
            if n == 0 { return Err(Error::Integrity); }
            count += n as u64;
            self.check_bytes()?;
            checkpoint(count)?;
            hash.update(&buf[..n]);
            if self.manifest.is_group_photo() {photo.extend_from_slice(&buf[..n]);}
            prefix.extend_from_slice(&buf[..n.min(Format::PREFIX_BYTES - prefix.len())]);
        }
        if self.bytes.read_at(&mut buf[..1],count)? != 0 { return Err(Error::Integrity); }
        // The birth's format is authoritative. A file staged under the old Other
        // classification must reproduce its original Document intent after restart.
        if format!("{:x}", hash.finalize()) != self.manifest.sha256
            || Format::detect(&prefix, self.manifest.format == Format::Mp4) != self.manifest.format {
            return Err(Error::StageChanged);
        }
        if self.manifest.is_group_photo() && crate::group_photo_image::validate(&photo).map_err(|_|Error::Integrity)?
            !=self.manifest.photo_source()? {return Err(Error::StageChanged);}
        self.check_bytes()
    }

    pub(super) fn restore_ready(owner:&AccountStorageBinding,expected:&super::PublicationIdentity,
        mut checkpoint:impl FnMut(u64)->Result<()>,before:impl FnOnce()->Result<()>)->Result<Manifest> {
        use std::io::Write;
        let readers=owner.stage_mutations()?.read_scope()?;
        let manifest=expected.manifest();let row=owner.owner();
        // Descriptive photo births cannot distinguish interrupted Ready from a
        // lost claim. No recovered metadata may reconstruct positive photo IO.
        if manifest.is_group_photo() {return Err(Error::Integrity);}
        if manifest.scope.account!=row.account_id || manifest.scope.plugin!=row.plugin_id
            || manifest.scope.account_created!=row.created_at {return Err(Error::TargetChanged);}
        let dir=open_stage(owner,&manifest.stage_id)?;
        let stage_lock=dir.lock()?;
        match fd::openat(dir.fd(),c"manifest.json",libc::O_PATH,0) {
            Ok(_)=>{
                // Never overwrite/reverse a Claim/Consumed/Discarded publication.
                drop(stage_lock);drop(dir);drop(readers);
                let proof=Self::verify_stage(owner,&manifest.stage_id,MAX_BYTES,None,Some(false),checkpoint)?;
                if super::PublicationIdentity::capture(owner,&proof.dir,proof.manifest())?!=*expected {
                    return Err(Error::StageChanged);
                }
                before()?;proof.recheck_ready()?;
                return Ok(proof.manifest.clone());
            }
            Err(error) if error.kind()==std::io::ErrorKind::NotFound=>{},
            Err(_)=>return Err(Error::Integrity),
        }
        let _mutation=owner.stage_mutations()?.begin()?;
        let only_bytes=||->Result<()> {
            let mut count=0;
            for item in std::fs::read_dir(format!("/proc/self/fd/{}",dir.fd()))? {
                if item?.file_name().as_bytes()!=b"bytes" || count!=0 {return Err(Error::Integrity);}
                count+=1;
            }
            if count!=1 {return Err(Error::Integrity);}
            dir.check()
        };
        only_bytes()?;
        if super::PublicationIdentity::capture(owner,&dir,manifest)?!=*expected {return Err(Error::StageChanged);}
        let probe=fd::openat(dir.fd(),c"bytes",libc::O_PATH,0)?;
        check_bytes(&dir,manifest,&probe)?;
        let bytes=fd::openat(dir.fd(),c"bytes",libc::O_RDONLY,0)?;
        check_bytes(&dir,manifest,&bytes)?;
        let proof=Self {dir:dir.clone(),manifest:manifest.clone(),bytes,_stage_lock:stage_lock,
            owner:owner.retain_binding(),_readers:readers};
        proof.check_contents(&mut checkpoint)?;only_bytes()?;
        let encoded=serde_json::to_vec(manifest).map_err(|_|Error::Integrity)?;
        if encoded.len() as u64>MANIFEST_CAP {return Err(Error::Integrity);}
        let mut metadata=fd::temp(&dir)?;metadata.write_all(&encoded)?;
        metadata.flush()?;metadata.sync_all()?;
        // Actual proof holds the original storage lease, byte FD and flock while
        // the FULL writer performs metadata-only checks. No IO runs in that tx.
        before()?;checkpoint(manifest.size)?;proof.check_bytes()?;only_bytes()?;
        fd::link(&dir,&metadata,c"manifest.json")?;
        dir.file.sync_all().map_err(|_|Error::Unknown)?;
        dir.bind(c"manifest.json",&metadata).map_err(|_|Error::Unknown)?;
        proof.recheck_ready().map_err(|_|Error::Unknown)?;
        Ok(manifest.clone())
    }

    pub fn manifest(&self) -> &Manifest { &self.manifest }

    /// Validate native Telegram MP4 metadata on the already-held Ready bytes.
    /// This grants no send authority and does not consume the stage.
    pub fn valid_telegram_video(&self) -> Result<bool> {
        if self.manifest.scope.plugin != "telegram" || self.manifest.format != Format::Mp4 {
            return Err(Error::Integrity);
        }
        self.recheck_ready()?;
        let valid = super::mp4::valid(&self.bytes, self.manifest.size);
        self.recheck_ready()?;
        Ok(valid)
    }

    pub(crate) fn original_publication(&self) -> Result<super::PublicationIdentity> {
        super::PublicationIdentity::capture(&self.owner, &self.dir, &self.manifest)
    }

    pub(crate) fn original_owner(&self) -> AccountStorageBinding {
        self.owner.retain_binding()
    }

    /// Revalidate an App phase publisher's held directory against this exact proof.
    /// No byte descriptor can escape into a ledger/source registry.
    pub fn check_directory(&self, directory: BorrowedFd<'_>) -> Result<()> {
        if fd::id_fd(directory)? != self.dir.identity { return Err(Error::StageChanged); }
        self.check_bytes()
    }

    pub fn recheck_ready(&self) -> Result<()> {
        self.check_bytes()?;
        check_layout(&self.dir)?;
        if read_manifest(&self.dir)? != self.manifest { return Err(Error::StageChanged); }
        Ok(())
    }

    pub(super) fn check_bytes(&self) -> Result<()> {
        if self.owner.is_revoked() { return Err(Error::TargetChanged); }
        check_bytes(&self.dir, &self.manifest, &self.bytes)
    }
}

pub(super) fn open_stage(owner: &AccountStorageBinding, id: &str) -> Result<Arc<Dir>> {
    let uploads=open_uploads(owner,false)?;
    let dir=uploads.child(&fd::cname(id.as_bytes())?,Policy::Private)?;
    if dir.identity.mount!=uploads.identity.mount {return Err(Error::Integrity);}
    dir.check()?;
    Ok(dir)
}

pub(super) fn open_uploads(owner:&AccountStorageBinding,create:bool)->Result<Arc<Dir>> {
    if owner.is_revoked() {return Err(Error::TargetChanged);}
    let uploads=owner.uploads();
    let account=uploads.parent().ok_or(Error::Integrity)?;
    let accounts=account.parent().ok_or(Error::Integrity)?;
    let data=accounts.parent().ok_or(Error::Integrity)?;
    if accounts.file_name().is_none_or(|v|v!="accounts")
        || uploads.file_name().is_none_or(|v|v!="uploads") {return Err(Error::Integrity);}
    let data=fd::data_dir(data)?;
    let accounts=data.child(c"accounts",Policy::Owner)?;
    let account=accounts.child(&fd::cname(account.file_name().ok_or(Error::Integrity)?.as_bytes())?,Policy::Owner)?;
    if accounts.identity.mount!=data.identity.mount || account.identity.mount!=accounts.identity.mount {
        return Err(Error::Integrity);
    }
    if create {
        match account.mkdir(c"uploads") {
            Ok(())=>{},Err(error) if error.kind()==std::io::ErrorKind::AlreadyExists=>{},
            Err(error)=>return Err(error.into()),
        }
    }
    let uploads=account.child(c"uploads",Policy::Private)?;
    if uploads.identity.mount!=account.identity.mount {return Err(Error::Integrity);}
    uploads.check()?;
    if create {account.file.sync_all()?;accounts.file.sync_all()?;data.file.sync_all()?;}
    if owner.is_revoked() {return Err(Error::TargetChanged);}
    Ok(uploads)
}

pub(super) fn check_layout(dir: &Dir) -> Result<()> {
    let mut count = 0;
    for item in std::fs::read_dir(format!("/proc/self/fd/{}", dir.fd()))? {
        let name = item?.file_name();
        if !matches!(name.as_bytes(), b"bytes" | b"manifest.json") || count == 2 {
            return Err(Error::Integrity);
        }
        count += 1;
    }
    if count != 2 { return Err(Error::Integrity); }
    dir.check()
}

fn check_bytes(dir: &Dir, manifest: &Manifest, file: &File) -> Result<()> {
    dir.bind(c"bytes", file).map_err(|_| Error::StageChanged)?;
    if fd::id(file)?.mount != dir.identity.mount
        || Fingerprint::from(file.metadata()?) != manifest.fingerprint {
        return Err(Error::StageChanged);
    }
    Ok(())
}

fn read_manifest(dir: &Dir) -> Result<Manifest> {
    read_manifest_file(dir).map(|(manifest, _)| manifest)
}

pub(super) fn read_manifest_file(dir: &Dir) -> Result<(Manifest, File)> {
    let probe = fd::openat(dir.fd(), c"manifest.json", libc::O_PATH, 0)?;
    let meta = probe.metadata()?;
    if fd::id(&probe)?.mount != dir.identity.mount || !meta.is_file()
        || meta.uid() != fd::uid() || meta.mode() & 0o7777 != 0o600
        || meta.nlink() != 1 || meta.len() > MANIFEST_CAP { return Err(Error::Integrity); }
    let file = fd::openat(dir.fd(), c"manifest.json", libc::O_RDONLY, 0)?;
    if fd::id(&file)? != fd::id(&probe)? { return Err(Error::StageChanged); }
    let fingerprint = Fingerprint::from(meta);
    let mut bytes = Vec::new();
    (&file).take(MANIFEST_CAP + 1).read_to_end(&mut bytes)?;
    dir.bind(c"manifest.json", &file)?;
    if bytes.len() as u64 != fingerprint.size || Fingerprint::from(file.metadata()?) != fingerprint {
        return Err(Error::StageChanged);
    }
    let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|_| Error::Integrity)?;
    manifest.check()?;
    Ok((manifest, file))
}
