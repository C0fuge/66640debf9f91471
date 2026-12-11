//! Anonymous ingress bytes owned by one original account, never a picker path.
use std::{
    fs::File,
    io::{self, Read, Seek, Write},
    os::unix::fs::MetadataExt,
    sync::Arc,
};

use super::{
    CopyInput, Error, Result, StagePublisher,
    fd::{self, Dir, Identity},
    manifest::Fingerprint,
    verify::open_uploads,
};
use crate::runtime::{AccountStorageBinding, AccountStorageObservation};

/// An app-minted, unlinked descriptor. There is no pathname or reopen operation.
pub struct ImportSpool {
    file: File,
    dir: Arc<Dir>,
    identity: Identity,
    owner: AccountStorageObservation,
    expected: u64,
    written: u64,
    sealed: Option<Fingerprint>,
}

impl StagePublisher {
    /// Open an anonymous descriptor under the exact protected account root.
    /// This does not publish an upload stage or retain a long-lived storage lease.
    pub async fn open_import(
        &self,
        binding: AccountStorageBinding,
        size: u64,
    ) -> Result<ImportSpool> {
        if size == 0 || size > super::MAX_BYTES {
            return Err(Error::TooLarge);
        }
        let issuer = self.issuer.clone();
        let stopped = self.jobs.stopped();
        let publisher = self.clone();
        self.jobs
            .run(move || {
                if stopped.is_cancelled() || !issuer.current(&binding.observation()) {
                    return Err(Error::TargetChanged);
                }
                let _allocation = publisher.allocations.try_lock().map_err(|_| Error::Busy)?;
                publisher.capacity_owned(&binding, size)?;
                let _mutation = binding.stage_mutations()?.begin()?;
                let dir = open_uploads(&binding, true)?;
                // O_EXCL with O_TMPFILE prevents even an accidental future linkat.
                let file = fd::openat(
                    dir.fd(),
                    c".",
                    libc::O_RDWR | libc::O_TMPFILE | libc::O_EXCL,
                    0o600,
                )?;
                let identity = fd::id(&file)?;
                let spool = ImportSpool {
                    dir,
                    file,
                    identity,
                    owner: binding.observation(),
                    expected: size,
                    written: 0,
                    sealed: None,
                };
                spool.check_extent()?;
                Ok(spool)
            })
            .await
            .map_err(|_| Error::Busy)?
    }
}

impl ImportSpool {
    pub fn offset(&self) -> u64 {
        self.written
    }

    pub fn append(&mut self, offset: u64, bytes: &[u8]) -> Result<u64> {
        if self.sealed.is_some()
            || offset != self.written
            || bytes.is_empty()
            || bytes.len() > 48 * 1024
            || bytes.len() as u64 > self.expected - self.written
        {
            return Err(Error::Integrity);
        }
        self.check_extent()?;
        self.file.write_all(bytes)?;
        self.written += bytes.len() as u64;
        self.check_extent()?;
        Ok(self.written)
    }

    /// Finalize exactly the advertised count. The original descriptor becomes
    /// the sole input of the regular verified stage publisher.
    pub fn seal(&mut self) -> Result<()> {
        if self.sealed.is_some() || self.written != self.expected {
            return Err(Error::Integrity);
        }
        let fingerprint = self.check_extent()?;
        self.file.rewind()?;
        self.sealed = Some(fingerprint);
        Ok(())
    }

    fn check_extent(&self) -> Result<Fingerprint> {
        if self.owner.is_revoked() {
            return Err(Error::TargetChanged);
        }
        self.dir.check()?;
        let meta = self.file.metadata()?;
        if !meta.is_file()
            || meta.nlink() != 0
            || meta.uid() != fd::uid()
            || meta.mode() & 0o7777 != 0o600
            || meta.len() != self.written
            || self.identity.mount != self.dir.identity.mount
            || fd::id(&self.file)? != self.identity
        {
            return Err(Error::StageChanged);
        }
        Ok(Fingerprint::from(meta))
    }
}

impl Read for ImportSpool {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        self.file.read(output)
    }
}
impl CopyInput for ImportSpool {
    fn check(&self) -> Result<()> {
        if self.sealed.as_ref() != Some(&self.check_extent()?) {
            return Err(Error::StageChanged);
        }
        Ok(())
    }
    fn publication_check(&self) -> Result<()> {
        self.check()
    }
}
