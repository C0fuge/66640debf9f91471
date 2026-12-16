//! Actual held cache descriptors shared by save and bounded viewer reads.
use crate::cache_file::{CacheFile,CacheFileError};
use ch_core::runtime::Core;

// Retain negative accounting through every actual cache descriptor, including
// the save chooser and an owned blocking copy after its async waiter is lost.
// The file and its anchored directories close before the scope, then the real
// directory lock. Accounting grants no historical-reader closure or deletion.
pub(crate) struct CacheRead {
    pub(crate) file: CacheFile,
    #[cfg(target_os="linux")]
    _read_scope: ch_core::managed_stage::StageReadScope,
    // Also retain the real process lock (and isolated demo root) after shutdown
    // aborts an async waiter while its blocking filesystem work still runs.
    #[cfg(target_os="linux")]
    pub(crate) owner_root:std::path::PathBuf,
    pub(crate) _directory:crate::DirectoryLifetime,
}
impl CacheRead {
    pub(crate) fn open(core:&Core, directory:crate::DirectoryLifetime, root:&std::path::Path, path:&std::path::Path)
        -> std::result::Result<Self,CacheFileError> {
        #[cfg(target_os="linux")]
        let read_scope=core.stage_mutations().read_scope().map_err(|error|match error {
            ch_core::managed_stage::Error::TargetChanged=>CacheFileError::Changed,
            _=>CacheFileError::Cancelled,
        })?;
        #[cfg(not(target_os="linux"))]
        let _=core;
        #[cfg(target_os="linux")]
        directory.0.check_for(core.data_dir()).map_err(|_|CacheFileError::Changed)?;
        let file=CacheFile::open(root,path)?;
        #[cfg(target_os="linux")]
        file.lock_shared()?;
        Ok(Self {file,#[cfg(target_os="linux")] _read_scope:read_scope,
            #[cfg(target_os="linux")] owner_root:core.data_dir().to_owned(),_directory:directory})
    }
}
