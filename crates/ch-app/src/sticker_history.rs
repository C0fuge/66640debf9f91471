//! Cached historical journal reading, independent from original native send permissions.
use super::*;
use std::{collections::BTreeMap,time::{Duration,Instant}};
#[derive(Clone)]
struct Cursor {owner:AccountStorageObservation,high:i64,before:i64,expires:Instant}
#[derive(Default)]
pub(super) struct Cursors(BTreeMap<String,Cursor>);
impl Cursors {pub(super) fn clear(&mut self){self.0.clear();}fn prune(&mut self){let now=Instant::now();self.0.retain(|_,c|c.expires>now&&!c.owner.is_revoked());}}
pub(super) struct Job {account:String,cursor:Option<String>,deadline:tokio::time::Instant}
fn receipt(row:&ch_db::HistoricalStickerSendRow)->Result<()> {
    let hex=row.id.len()==32&&row.id.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b));
    let native=row.message_id.as_ref().is_some_and(|id|id.parse::<i32>().ok().filter(|n|*n>0).is_some_and(|n|n.to_string()==*id));
    let code=row.error_code.as_deref();
    if !hex||!match row.phase.as_str(){"queued"|"sending"=>row.message_id.is_none()&&code.is_none(),"sent"=>native&&code.is_none(),"refused"=>row.message_id.is_none()&&matches!(code,Some("conflict"|"unavailable"|"unsupported"|"invalidResult")),"unknown"=>row.message_id.is_none()&&code==Some("outcomeUnknown"),_=>false}{return Err(Failure::Unsupported);}Ok(())
}
impl Service {
    pub(crate) async fn list_sticker_send_receipts(self:&Arc<Self>,account:String,limit:u32,cursor:Option<String>)->Result<Value> {
        if !is_valid_id(&account)||limit!=32||cursor.as_ref().is_some_and(|c|c.is_empty()||c.len()>4096){return Err(Failure::Invalid);}
        self.admit(super::Job::StickerHistory(Box::new(Job {account,cursor,deadline:tokio::time::Instant::now()+Duration::from_secs(60)}))).await
    }
    pub(super) async fn sticker_history_work(self:&Arc<Self>,job:Job,life:Arc<Life>)->Result<Value> {
        let _actual=life.clone();
        let current=if let Some(token)=&job.cursor {let mut cursors=self.sticker_history.lock().unwrap_or_else(|e|e.into_inner());cursors.prune();Some(cursors.0.get(token).filter(|c|c.owner.owner().account_id==job.account).cloned().ok_or(Failure::Conflict)?)}else{None};
        // The real async issuer performs its own account DB work. Only this original observation
        // is then used for the actual paged snapshot and final adoption; never recapture on failure.
        let owner=if let Some(cursor)=&current {cursor.owner.clone()}else{self.core.accounts().storage_observation_for(&job.account).await?};
        let live=||->Result<()> {if owner.is_revoked()||self.stop.is_cancelled()||tokio::time::Instant::now()>=job.deadline||current.as_ref().is_some_and(|c|c.expires<=Instant::now()){return Err(Failure::Unavailable);}Ok(())};live()?;
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;live()?;
        let original=owner.clone();let service=self.clone();let deadline=job.deadline;let prior=current.clone();let account=job.account.clone();
        let value=self.read_with_enabled("sticker_history_page",life,binding,false,move|db|{
            if original.is_revoked()||service.stop.is_cancelled()||tokio::time::Instant::now()>=deadline||prior.as_ref().is_some_and(|c|c.expires<=Instant::now()){return Err(Failure::Unavailable);}
            let high=if let Some(cursor)=&prior{cursor.high}else{ch_db::sticker_send_high_water(db.conn(),&account)?};
            let rows=ch_db::sticker_send_history_page(db.conn(),&account,high,prior.as_ref().map(|c|c.before))?;
            let mut items=Vec::with_capacity(rows.len().min(32));let mut last=None;
            for (index,row) in rows.iter().enumerate() {
                if row.plugin_id!=original.owner().plugin_id||row.account_created_at!=original.owner().created_at {return Err(Failure::Unsupported);}receipt(row)?;
                let target=ch_core::sticker_sends::historical_destination(db.conn(),&account,&row.target_json).map_err(|_|Failure::Unsupported)?;
                if index<32 {last=Some(row.row_id);items.push(json!({"sendId":row.id,"thread":{"accountId":account,"chatId":target.chat_id,"topicId":target.topic_id},"destinationTitle":target.title,"status":row.phase,"messageId":row.message_id,"errorCode":row.error_code,"createdAt":row.created_at.to_string(),"updatedAt":row.updated_at.to_string()}));}
            }
            let next=if rows.len()>32 {Some(Cursor {owner:original.clone(),high,before:last.ok_or(Failure::Internal)?,expires:prior.as_ref().map_or_else(||Instant::now()+Duration::from_secs(300),|c|c.expires)})}else{None};
            let mut result=json!({"accountId":account,"source":"cachedJournal","historicalOnly":true,"items":items,"nextCursor":next.as_ref().map(|_|"0".repeat(32))});
            if serde_json::to_vec(&result).map_err(|_|Failure::Internal)?.len()>256*1024{return Err(Failure::Unsupported);}
            if let Some(next)=next {let mut cursors=service.sticker_history.lock().unwrap_or_else(|e|e.into_inner());cursors.prune();
        if cursors.0.len()>=128{return Err(Failure::Conflict);}let token=sticker_favorites::token().ok_or(Failure::Internal)?;
        if cursors.0.contains_key(&token){return Err(Failure::Conflict);}cursors.0.insert(token.clone(),next);result["nextCursor"]=json!(token);}
            if original.is_revoked()||service.stop.is_cancelled()||tokio::time::Instant::now()>=deadline{return Err(Failure::Unavailable);}Ok(result)
        }).await?;
        #[cfg(test)] self.at("sticker_history_projected");
        live()?;Ok(value)
    }
}

#[cfg(test)]
#[path="sticker_history_tests.rs"]
mod tests;
