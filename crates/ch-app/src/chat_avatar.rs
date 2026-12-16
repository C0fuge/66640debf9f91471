//! Selected-chat avatars through an account-owned cached image descriptor.
use super::*;
use crate::cached_media::ScopedPreviewTarget;
use ch_protocol::{
    events::AvatarKind,
    methods::{AvatarSize, AvatarsDownloadParams, AvatarsDownloadResult},
};
use std::path::PathBuf;

pub(super) struct Job {
    thread: Thread,
    owner: AccountStorageObservation,
    run: CancellationToken,
    caps: Arc<Capabilities>,
}

impl Service {
    pub(crate) async fn open_chat_avatar(self:&Arc<Self>, mut thread:Thread, owner:AccountStorageObservation)->Result<Value> {
        if !is_valid_id(&thread.account_id) || !is_valid_id(&thread.chat_id) || thread.chat_id.starts_with("local:")
            || owner.owner().account_id!=thread.account_id {return Err(Failure::Invalid);}
        thread.topic_id=None;
        let plugin=&owner.owner().plugin_id;
        let run=self.core.host().running_account_token(plugin,&thread.account_id).ok_or(Failure::Unavailable)?;
        let caps=self.core.host().plugin_state(plugin).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        self.live(&owner,&run,&caps,"avatars")?;
        self.admit(super::Job::ChatAvatar(Box::new(Job {thread,owner,run,caps}))).await
    }

    pub(super) async fn chat_avatar_work(self:&Arc<Self>,job:Job,life:Arc<Life>)->Result<Value> {
        let Job {thread,owner,run,caps}=job;
        #[cfg(target_os = "linux")]
        let _publication = self.viewer.avatar_producers.try_read().map_err(|_| Failure::Conflict)?;
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;
        let requested=thread.clone();
        let view=self.read("chat_avatar",life.clone(),binding,move |db|Target::capture(db,&requested)).await?;
        self.live(&owner,&run,&caps,"avatars")?;
        let original_path=view.chat.avatar_path.clone();
        let path=if let Some(path)=original_path.clone() {Some(path)}else{
            let params=AvatarsDownloadParams {account_id:thread.account_id.clone(),kind:AvatarKind::Chat,id:thread.chat_id.clone(),size:Some(AvatarSize::Small)};
            let params=serde_json::to_value(params).map_err(|_|Failure::Internal)?;
            let raw=self.call_read(&owner.owner().plugin_id,"avatars.download",params,&run).await?;
            let reply:AvatarsDownloadResult=serde_json::from_value(raw).map_err(|_|Failure::Internal)?;
            reply.path
        };
        self.live(&owner,&run,&caps,"avatars")?;
        let Some(path)=path else {return Ok(Value::Null);};
        if path.is_empty() || path.len()>4096 {return Err(Failure::Invalid);}
        let selected=path.clone();
        let read_owner=owner.clone();
        let read_run=run.clone();
        let service=Arc::downgrade(self);
        let check=Arc::new(move||service.upgrade().ok_or(Failure::Unavailable)?.live(&read_owner,&read_run,&caps,"avatars"));
        let db_check=Arc::new(move|db:&Db| {
            view.check(db,&thread)?;
            let current=ch_db::get_conversation(db.conn(),&thread.account_id,&thread.chat_id)?.ok_or(Failure::Missing)?;
            // The original SDK publishes avatar.ready before replying. Its ingest
            // can still be queued when the media descriptor opens.
            if current.avatar_path.as_ref()!=Some(&selected)&&current.avatar_path!=original_path {return Err(Failure::Conflict);}
            Ok(())
        });
        self.viewer.open_scoped_preview(ScopedPreviewTarget {owner,run,scope:CancellationToken::new(),video:false,check,db_check},PathBuf::from(path),life).await
    }
}
