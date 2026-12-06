//! Safe read-only summaries sharing the pinned service's actual four-job pool.
use super::*;
use crate::replies::Selection;
use ch_db::MessageRow;
use ch_protocol::{dto::Profile,methods::{ContactsInfoParams,ProfileGetParams,ProfileResult}};

pub(super) struct SenderTarget {pub(super) scope:Target,pub(super) message:MessageRow}
impl SenderTarget {
    pub(super) fn capture(db:&Db,thread:&Thread,selection:&Selection)->Result<Self> {
        let scope=Target::capture(db,thread)?;
        let message=ch_db::get_message(db.conn(),scope.chat.id,&selection.message_id)?.ok_or(Failure::Missing)?;
        if message.id.to_string()!=selection.row_key || message.is_deleted() || message.is_scheduled
            || message.message_id.starts_with("local:") || !matches!(message.direction.as_str(),"in"|"out")
            || matches!(message.delivery.as_deref(),Some("sending"|"failed"))
            || thread.topic_id.is_some() && message.topic_id!=thread.topic_id {return Err(Failure::Conflict);}
        if !message.sender_id.as_deref().is_some_and(|id|is_valid_id(id) && !id.starts_with("local:")) {return Err(Failure::Unsupported);}
        Ok(Self {scope,message})
    }
    fn check(&self,db:&Db,thread:&Thread,selection:&Selection)->Result<()> {
        self.scope.check(db,thread)?;
        let current=Self::capture(db,thread,selection)?.message;let old=&self.message;
        if current.id!=old.id || current.conversation_id!=old.conversation_id || current.message_id!=old.message_id
            || current.created_at!=old.created_at || current.sent_at!=old.sent_at || current.topic_id!=old.topic_id
            || current.direction!=old.direction || current.sender_id!=old.sender_id {return Err(Failure::Conflict);}
        Ok(())
    }
}
fn summary(profile:Profile)->Result<Value> {
    if !is_valid_id(&profile.user_id) || profile.user_id.starts_with("local:") {return Err(Failure::Internal);}
    if profile.birthday.as_deref().is_some_and(|birthday| {
        let bytes=birthday.as_bytes();
        let offset=if bytes.len()==10 && bytes[..4].iter().all(u8::is_ascii_digit) {4}
            else if bytes.len()==7 && bytes[0]==b'-' {1} else {return true;};
        bytes[offset]!=b'-' || bytes[offset+3]!=b'-'
            || !bytes[offset+1..offset+3].iter().all(u8::is_ascii_digit)
            || !bytes[offset+4..].iter().all(u8::is_ascii_digit)
    }) {return Err(Failure::Internal);}
    let status=profile.status.map(|status|json!({"state":status.state.as_str(),
        "lastSeenAt":status.last_seen_at.map(|value|value.unix_millis().to_string()),
        "until":status.until.map(|value|value.unix_millis().to_string())}));
    Ok(json!({"userId":profile.user_id,"displayName":profile.display_name,
        "firstName":profile.first_name,"lastName":profile.last_name,"username":profile.username,
        "phone":profile.phone,"bio":profile.bio,"birthday":profile.birthday,
        "isBlocked":profile.is_blocked,"isContact":profile.is_contact,"isPremium":profile.is_premium,
        "commonChatsCount":profile.common_chats_count.map(|value|value.to_string()),"status":status}))
}
impl Service {
    pub(crate) async fn own_profile(self:&Arc<Self>,account_id:String)->Result<Value> {
        self.admit_sign_out_sibling(&account_id);
        if !is_valid_id(&account_id) {return Err(Failure::Invalid);}
        self.admit(Job::OwnProfile {account_id}).await
    }
    pub(crate) async fn sender_profile(self:&Arc<Self>,thread:Thread,selection:Selection,owner:AccountStorageObservation)->Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        if !is_valid_id(&thread.account_id) || !is_valid_id(&thread.chat_id)
            || thread.topic_id.as_deref().is_some_and(|id|!is_valid_id(id)) {return Err(Failure::Invalid);}
        self.admit(Job::SenderProfile {thread,selection,owner:Box::new(owner)}).await
    }
    pub(super) async fn own_profile_work(self:&Arc<Self>,account_id:String,life:Arc<Life>)->Result<Value> {
        // Capture the genuine Accounts generation before consulting any other metadata.
        let owner=self.core.accounts().storage_observation_for(&account_id).await?;
        self.profile_work(account_id,owner,None,life).await
    }
    pub(super) async fn sender_profile_work(self:&Arc<Self>,thread:Thread,selection:Selection,owner:AccountStorageObservation,life:Arc<Life>)->Result<Value> {
        self.profile_work(thread.account_id.clone(),owner,Some((thread,selection)),life).await
    }
    async fn profile_work(self:&Arc<Self>,account_id:String,owner:AccountStorageObservation,sender:Option<(Thread,Selection)>,life:Arc<Life>)->Result<Value> {
        let capability=if sender.is_some() {"contacts.info"} else {"profile"};
        let method=if sender.is_some() {"contacts.info"} else {"profile.get"};
        let plugin=owner.owner().plugin_id.clone();
        let caps=self.core.host().plugin_state(&plugin).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        if !caps.has(capability) {return Err(Failure::Unsupported);}
        let run=self.core.host().running_account_token(&plugin,&account_id).ok_or(Failure::Unavailable)?;
        self.live(&owner,&run,&caps,capability)?;
        let user_original=sender.as_ref().map(|_|self.user_original(owner.clone(),run.clone(),caps.clone())).transpose()?;
        let photo=self.capture_photo(&owner,&run,&caps).await;
        self.live(&owner,&run,&caps,capability)?;
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;
        let selected=sender.clone();
        let target=self.read("profile_capture",life.clone(),binding,move|db|selected.as_ref()
            .map(|(thread,selection)|SenderTarget::capture(db,thread,selection)).transpose()).await?;
        self.live(&owner,&run,&caps,capability)?;
        let expected=target.as_ref().and_then(|target|target.message.sender_id.clone());
        let params=if let Some(user_id)=expected.as_ref() {
            serde_json::to_value(ContactsInfoParams {account_id:account_id.clone(),user_id:user_id.clone()})
        } else {serde_json::to_value(ProfileGetParams {account_id:account_id.clone()})}.map_err(|_|Failure::Internal)?;
        let raw=self.call_read(&plugin,method,params,&run).await?;
        #[cfg(test)] self.at("profile_reply");
        self.live(&owner,&run,&caps,capability)?;
        let result:ProfileResult=serde_json::from_value(raw).map_err(|_|Failure::Internal)?;
        if expected.as_ref().is_some_and(|id|*id!=result.profile.user_id) {return Err(Failure::Internal);}
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;
        let registry=self.user_controls.clone();let core=self.core.clone();let stop=self.stop.clone();
        let final_user_control=user_original.clone();let final_photo=photo.clone();let service=self.clone();
        let generations:Vec<_>=target.as_ref().map(|t|t.scope.generation.clone()).into_iter().collect();
        let mut value=self.read("profile_projection",life.clone(),binding,move|db| {
            if let (Some(target),Some((thread,selection)))=(&target,&sender) {target.check(db,thread,selection)?;}
            let projected=summary(result.profile.clone())?;
            let photo_context=photo.as_ref().filter(|_|serde_json::to_vec(&projected).is_ok_and(|v|v.len()<=128*1024)).and_then(|capture|capture.issue_profile(&service,db,&result.profile,match (&target,&sender) {(Some(t),Some((thread,selection)))=>Some((thread,selection,t)),_=>None}));
            let contact_context=match (&target,&sender,user_original.clone()) {
                (Some(target),Some((thread,selection)),Some(original))=>contacts_controls::contact_management::issue_sender(&registry,original,&core,&stop,db,(thread,selection,target),&result.profile),
                _=>None,
            };
            let context=match (&target,&sender,user_original) {
                (Some(target),Some((thread,selection)),Some(original))=>contacts_controls::issue_sender(&registry,original,&core,&stop,db,(thread,selection,target),&result.profile),
                _=>None,
            };
            Ok(json!({"accountId":account_id,"profile":projected,"userContext":context,"contactContext":contact_context,"photoContext":photo_context}))
        }).await?;
        if !generations.is_empty() {self.validate_history_projection(&owner,generations,life).await?;}
        self.live(&owner,&run,&caps,capability)?;
        if final_photo.as_ref().is_some_and(|capture|!capture.current(self)) {value["photoContext"]=Value::Null;}
        if final_user_control.as_ref().is_some_and(|original|original.current(&self.core,&self.stop).is_err()) {value["userContext"]=Value::Null;value["contactContext"]=Value::Null;}
        Ok(value)
    }
}

#[cfg(test)]
#[path="profile_cards_tests.rs"]
mod tests;
