//! Public ADR0072 consumer seam. No raw-call or mutation authority is exported.
use super::*;
use crate::host::supervisor::profile_photos::{Call, Input, Output};
use crate::host::{ProfilePhotoOrigin, ProfilePhotoRead, ProfilePhotoWorkOwner};
use std::time::{Duration, Instant};
impl HostHandle {
    /// Capture before the original successful profile/contact projection. Retain
    /// this exact origin with the consumer's independent source proof; never
    /// recapture by account ID at open. Missing known self/exact support refuses.
    pub async fn capture_profile_photo_origin(
        &self,
        storage: crate::runtime::AccountStorageObservation,
    ) -> Result<ProfilePhotoOrigin, HostError> {
        let owner = storage.owner();
        self.invalidate_pinned_order_authority(&owner.plugin_id,&owner.account_id);
        self.invalidate_folder_rules_authority(&owner.plugin_id,&owner.account_id);
        let producer = self
            .source_producer(&owner.plugin_id, &owner.account_id)
            .await?;
        match self
            .profile_photo_call(
                Input::Capture {
                    producer,
                    storage: Box::new(storage),
                },
                CancellationToken::new(),
                None,
            )
            .await?
        {
            Output::Origin(origin) => Ok(*origin),
            _ => Err(HostError::ShuttingDown),
        }
    }
    /// Exactly one bounded read on the retained original origin. Pass the SAME
    /// actual metadata job admitted by App before DB/Host/file awaits, not a
    /// dummy Arc or a new task counter. Keep a clone through guarded cache IO.
    /// The caller also checks exact original target/source before every await
    /// and final adoption. A successful empty path has only bounded-read meaning.
    pub async fn read_original_profile_photo(
        &self,
        origin: &ProfilePhotoOrigin,
        user_id: String,
        cancel: CancellationToken,
        actual: ProfilePhotoWorkOwner,
        app_deadline: Instant,
    ) -> Result<ProfilePhotoRead, HostError> {
        let deadline = app_deadline.min(Instant::now() + Duration::from_secs(60));
        self.invalidate_pinned_order_authority(&origin.storage().owner().plugin_id,origin.account_id());
        self.invalidate_folder_rules_authority(&origin.storage().owner().plugin_id,origin.account_id());
        self.invalidate_chat_leave_authority(&origin.storage().owner().plugin_id, origin.account_id());
        // This wraps, rather than replaces, the SAME actual consumer guard.
        // Command, retained record, real writer and returned read share it, so
        // account removal cannot use logical account.stop as reader closure.
        let actual = origin
            .storage()
            .retain_original_work(actual)
            .map_err(|_| HostError::ShuttingDown)?;
        match self
            .profile_photo_call(Input::read(origin, user_id, deadline), cancel, Some(actual))
            .await?
        {
            Output::Read(value) => Ok(*value),
            _ => Err(HostError::ShuttingDown),
        }
    }
    async fn profile_photo_call(
        &self,
        input: Input,
        cancel: CancellationToken,
        actual: Option<ProfilePhotoWorkOwner>,
    ) -> Result<Output, HostError> {
        let plugin = input.plugin().to_owned();
        let command = self.supervisor(&plugin)?.ok_or(HostError::ShuttingDown)?;
        struct Caller(Option<CancellationToken>);
        impl Drop for Caller {
            fn drop(&mut self) {
                if let Some(token) = self.0.take() {
                    token.cancel();
                }
            }
        }
        let cancel = cancel.child_token();
        let mut caller = Caller(Some(cancel.clone()));
        let (reply, receive) = oneshot::channel();
        command
            .send(Command::ProfilePhotos(Box::new(Call {
                input,
                cancel,
                actual,
                reply,
            })))
            .await
            .map_err(|_| HostError::ShuttingDown)?;
        let result = receive.await.map_err(|_| HostError::ShuttingDown)?;
        caller.0 = None;
        result
    }
}
