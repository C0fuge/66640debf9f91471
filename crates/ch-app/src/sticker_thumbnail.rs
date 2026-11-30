//! Purpose-issued reusable thumbnail reads; no favorite or History authority.
use super::*;
use ch_protocol::methods::{StickersThumbParams,PathResult};
use crate::cached_media::{Service as Viewer,StickerThumbnailTarget};

pub(in crate::pinned) struct ThumbnailJob {proof:Proof,sticker:String,selected:Preview,viewer:Arc<Viewer>,deadline:tokio::time::Instant}
impl ThumbnailJob {
    pub(crate) fn viewer(&self)->Arc<Viewer> {self.viewer.clone()}
    fn live(&self,service:&Service)->Result<()> {
        self.original(service)?;
        if self.proof.expires<=Instant::now()||tokio::time::Instant::now()>=self.deadline {return Err(Failure::Conflict);}Ok(())
    }
    fn original(&self,service:&Service)->Result<()> {
        self.proof.original.current(service)?;
        if !self.proof.valid_origin()||self.proof.original.flight.me.is_none()||self.proof.issued.get(&self.sticker)!=Some(&self.selected) {return Err(Failure::Conflict);}
        self.proof.original.flight.require("stickers.thumb",&json!({"account_id":self.proof.original.flight.account,"sticker_id":self.sticker}))
    }
}
impl Service {
    pub(crate) async fn open_sticker_thumbnail(self:&Arc<Self>,account:String,sticker:String,context:String,viewer:Arc<Viewer>)->Result<Value> {
        if !is_valid_id(&account)||!is_valid_id(&sticker)||!valid_context(&context) {return Err(Failure::Invalid);}
        let proof={let mut controls=lock(&self.sticker_favorites);controls.prune();controls.preview_entries.get(&context).filter(|proof|proof.original.flight.account==account).cloned().ok_or(Failure::Conflict)?};
        let selected=proof.issued.get(&sticker).cloned().ok_or(Failure::Invalid)?;
        let job=ThumbnailJob {proof,sticker,selected,viewer,deadline:tokio::time::Instant::now()+DEADLINE};job.live(self)?;
        self.admit(super::super::Job::StickerThumbnail(Box::new(job))).await
    }
    async fn thumbnail_check(self:&Arc<Self>,job:&ThumbnailJob,life:Arc<Life>)->Result<()> {
        job.live(self)?;
        let binding=self.core.accounts().storage_binding_for_observation(&job.proof.original.owner).await?;job.live(self)?;
        let held=job.proof.clone();let sticker=job.sticker.clone();let selected=job.selected.clone();let service=self.clone();let deadline=job.deadline;
        self.read("sticker_thumbnail_check",life,binding,move|_| {
            held.original.current(&service)?;
            if held.expires<=Instant::now()||tokio::time::Instant::now()>=deadline||held.issued.get(&sticker)!=Some(&selected) {return Err(Failure::Conflict);}Ok(())
        }).await?;job.live(self)
    }
    pub(in crate::pinned) async fn sticker_thumbnail_work(self:&Arc<Self>,job:ThumbnailJob,life:Arc<Life>)->Result<Value> {
        let _actual=life.clone();self.thumbnail_check(&job,life).await?;job.live(self)?;
        let original=&job.proof.original;let flight=&original.flight;
        let params=serde_json::to_value(StickersThumbParams {account_id:flight.account.clone(),sticker_id:job.sticker.clone()}).map_err(|_|Failure::Internal)?;
        let cancel=flight.run.child_token();let call=self.core.host().call_raw(&flight.plugin,"stickers.thumb",params,Some(cancel.clone()));tokio::pin!(call);
        let result=tokio::select! {biased;_=self.stop.cancelled()=>{cancel.cancel();call.as_mut().await},_=tokio::time::sleep_until(job.deadline)=>{cancel.cancel();call.as_mut().await},result=call.as_mut()=>result};
        #[cfg(test)] self.at("sticker_thumbnail_reply");
        job.live(self)?;let raw=result.map_err(|error|Failure::from(&error))?;
        if !raw.is_object()||serde_json::to_vec(&raw).map_err(|_|Failure::Internal)?.len()>16384 {return Err(Failure::Unsupported);}
        let result:PathResult=serde_json::from_value(raw).map_err(|_|Failure::Internal)?;
        let path=result.path.filter(|path|!path.is_empty()&&path.len()<=8192).ok_or(Failure::Unavailable)?;
        // Only this exact issued observation becomes the purpose target. No
        // current lookup, raw native ID join, MessageRow or History selection.
        let held=job.proof.clone();let selected=job.selected.clone();let sticker=job.sticker.clone();let service=self.clone();
        let expires=held.expires;let deadline=job.deadline;
        let target=StickerThumbnailTarget {admission:Arc::new(move|| {
            if expires<=Instant::now()||tokio::time::Instant::now()>=deadline {return Err(Failure::Conflict);}Ok(())
        }),owner:held.original.owner.clone(),run:held.original.flight.run.clone(),scope:held.original.scope.revoke.clone(),check:Arc::new(move|| {
            held.original.current(&service)?;
            if held.original.flight.me.is_none()||held.issued.get(&sticker)!=Some(&selected) {return Err(Failure::Conflict);}
            held.original.flight.require("stickers.thumb",&json!({"account_id":held.original.flight.account,"sticker_id":sticker}))
        })};
        job.live(self)?;let descriptor=job.viewer.open_sticker_thumbnail(target,std::path::PathBuf::from(path)).await?;
        if let Err(error)=job.live(self) {if let Some(id)=descriptor["sessionId"].as_str() {let _=job.viewer.close_session(id);}return Err(error);}Ok(descriptor)
    }
}
