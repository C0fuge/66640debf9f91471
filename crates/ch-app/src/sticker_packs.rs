//! Explicit ordinary pack reads, with genuine Pack-origin document proofs.
use super::*;
use super::sticker_favorites::{Flight,Original,Proof,Origin,Preview};
use ch_protocol::{dto::{StickerPack,StickerPackKind},methods::{PacksResult,PackResult,AccountParams,PackParams}};
use serde::Serialize;
use std::{collections::BTreeMap,time::{Duration,Instant}};
#[derive(Clone,Serialize)]
#[serde(rename_all="camelCase")]
struct Summary {pack_id:String,title:String,short_name:Option<String>,count:Option<String>,installed:Option<bool>}
fn summary(raw:&Value,pack:StickerPack,requested:Option<&str>)->Result<Summary> {
    if !is_valid_id(&pack.id)||pack.kind!=StickerPackKind::Stickers||pack.title.len()>4096||pack.short_name.as_ref().is_some_and(|s|s.len()>4096){return Err(Failure::Unsupported);}
    Ok(Summary {pack_id:requested.unwrap_or(&pack.id).into(),title:pack.title,short_name:pack.short_name,count:raw.get("count").map(|_|pack.count.to_string()),installed:pack.installed})
}
fn bounded(value:Value)->Result<Value> {if serde_json::to_vec(&value).map_err(|_|Failure::Internal)?.len()>128*1024{return Err(Failure::Unsupported);}Ok(value)}
fn vector(raw:&Value,key:&str)->Result<()> {if raw.get(key).and_then(Value::as_array).is_none_or(|rows|rows.len()>4096)||serde_json::to_vec(raw).map_err(|_|Failure::Internal)?.len()>192*1024{return Err(Failure::Unsupported);}Ok(())}
#[derive(Clone)]
struct Context {original:Original,issued:BTreeMap<String,Summary>,expires:Instant}
#[derive(Default)]
pub(super) struct Contexts(BTreeMap<String,Context>);
impl Contexts {
    pub(super) fn clear(&mut self){self.0.clear();}
    fn prune(&mut self){let now=Instant::now();self.0.retain(|_,p|p.expires>now&&!p.original.owner.is_revoked()&&!p.original.flight.run.is_cancelled()&&!p.original.scope.revoke.is_cancelled());}
    fn issue(&mut self,context:Context)->Option<String>{self.prune();
        if self.0.len()>=128{return None;}let token=sticker_favorites::token()?;
        if self.0.contains_key(&token){return None;}self.0.insert(token.clone(),context);Some(token)}
}
enum Operation {List(Flight),Detail {context:Box<Context>,pack:String,target:Option<Box<StickerSendTarget>>,reply_owner:Option<Box<AccountStorageObservation>>}}
pub(super) struct Job {operation:Operation,deadline:tokio::time::Instant}
impl Job {fn live(&self,service:&Service,original:&Original)->Result<()> {original.current(service)?;
        if tokio::time::Instant::now()>=self.deadline||matches!(&self.operation,Operation::Detail {context,..} if context.expires<=Instant::now()){return Err(Failure::Unavailable);}Ok(())}}
impl Service {
    pub(crate) async fn list_installed_sticker_packs(self:&Arc<Self>,account:String)->Result<Value>{if !is_valid_id(&account){return Err(Failure::Invalid);}let flight=Flight::capture(self,&account)?;self.admit(super::Job::StickerPack(Box::new(Job {operation:Operation::List(flight),deadline:tokio::time::Instant::now()+Duration::from_secs(60)}))).await}
    pub(crate) async fn get_sticker_pack_choices(self:&Arc<Self>,account:String,pack:String,context:String,target:Option<StickerSendTarget>)->Result<Value> {
        if !is_valid_id(&account)||!is_valid_id(&pack)||context.is_empty()||context.len()>4096||target.as_ref().is_some_and(|t|t.thread.account_id!=account||!is_valid_id(&t.thread.chat_id)||t.thread.topic_id.as_deref().is_some_and(|id|!is_valid_id(id))){return Err(Failure::Invalid);}
        let context={let mut contexts=self.sticker_packs.lock().unwrap_or_else(|e|e.into_inner());contexts.prune();contexts.0.get(&context).filter(|p|p.original.flight.account==account&&p.issued.contains_key(&pack)).cloned().ok_or(Failure::Conflict)?};context.original.current(self)?;
        let reply_owner=target.as_ref().and_then(|t|t.reply_to.as_ref()).map(|r|self.replies.replies.resolve(&account,r)).transpose()?;
        self.admit(super::Job::StickerPack(Box::new(Job {operation:Operation::Detail {context:Box::new(context),pack,target:target.map(Box::new),reply_owner:reply_owner.map(Box::new)},deadline:tokio::time::Instant::now()+Duration::from_secs(60)}))).await
    }
    async fn pack_call(&self,job:&Job,original:&Original,method:&'static str,params:Value)->Result<Value> {
        job.live(self,original)?;original.flight.require(method,&params)?;let cancel=original.flight.run.child_token();let call=self.core.host().call_raw(&original.flight.plugin,method,params,Some(cancel.clone()));tokio::pin!(call);
        let result=tokio::select! {biased;_=self.stop.cancelled()=>{cancel.cancel();call.as_mut().await},_=tokio::time::sleep_until(job.deadline)=>{cancel.cancel();call.as_mut().await},result=call.as_mut()=>result};
        #[cfg(test)] self.at("sticker_pack_reply");
        job.live(self,original)?;result.map_err(|e|Failure::from(&e))
    }
    pub(super) async fn sticker_pack_work(self:&Arc<Self>,job:Job,life:Arc<Life>)->Result<Value> {
        let _actual=life.clone();
        let original=match &job.operation {
            Operation::List(flight)=>{flight.control(self)?;let owner=self.core.accounts().storage_observation_for(&flight.account).await?;flight.control(self)?;
        if owner.owner().plugin_id!=flight.plugin{return Err(Failure::Conflict);}let scope=self.sticker_favorites.lock().unwrap_or_else(|e|e.into_inner()).read_scope(&flight.account)?;Original {owner,flight:flight.clone(),scope}},
            Operation::Detail {context,..}=>context.original.clone(),
        };job.live(self,&original)?;
        let send=if let Operation::Detail {target:Some(target),reply_owner,..}=&job.operation {Some((target.as_ref().clone(),self.capture_sticker_send_target(&original,target.as_ref().clone(),reply_owner.as_ref().map(|o|o.as_ref().clone()),life.clone()).await?))}else{None};
        let (method,params)=match &job.operation {Operation::List(_)=>("stickers.packs",serde_json::to_value(AccountParams {account_id:original.flight.account.clone()})),Operation::Detail {pack,..}=>("stickers.pack",serde_json::to_value(PackParams {account_id:original.flight.account.clone(),pack_id:pack.clone()}))};
        let raw=self.pack_call(&job,&original,method,params.map_err(|_|Failure::Internal)?).await?;
        enum Projection {List {items:Vec<Summary>,issued:BTreeMap<String,Summary>},Detail {pack:Summary,items:Vec<Preview>,issued:BTreeMap<String,Preview>}}
        let projected=match &job.operation {
            Operation::List(_)=>{vector(&raw,"packs")?;let result:PacksResult=serde_json::from_value(raw.clone()).map_err(|_|Failure::Internal)?;let mut seen=BTreeSet::new();let mut items=Vec::new();let mut issued=BTreeMap::new();
                for (index,pack) in result.packs.into_iter().enumerate(){if !seen.insert(pack.id.clone()){return Err(Failure::Unsupported);}let item=summary(&raw["packs"][index],pack,None)?;
        if index<200{issued.insert(item.pack_id.clone(),item.clone());items.push(item);}}
                bounded(json!({"accountId":original.flight.account,"items":items,"coverage":"prefix","packContext":"0".repeat(32)}))?;Projection::List {items,issued}},
            Operation::Detail {pack,..}=>{vector(&raw,"stickers")?;let result:PackResult=serde_json::from_value(raw.clone()).map_err(|_|Failure::Internal)?;let raw_pack=result.pack.id.clone();let summary=summary(&raw["pack"],result.pack,Some(pack))?;
                if summary.count.as_ref().is_some_and(|count|count.parse::<u64>().ok()!=Some(result.stickers.len() as u64)){return Err(Failure::Unsupported);}
                let mut seen=BTreeSet::new();let mut items=Vec::new();let mut issued=BTreeMap::new();for (index,sticker) in result.stickers.into_iter().enumerate(){if sticker.pack_id.as_ref().is_some_and(|id|id!=&raw_pack)||!seen.insert(sticker.id.clone()){return Err(Failure::Unsupported);}let id=sticker.id.clone();let item=sticker_favorites::preview(sticker)?;
        if index<200{issued.insert(id,item.clone());items.push(item);}}
                bounded(json!({"accountId":original.flight.account,"pack":summary,"items":items,"coverage":"prefix","actionContext":null,"previewContext":"0".repeat(32),"sendContext":"0".repeat(98)}))?;Projection::Detail {pack:summary,items,issued}},
        };
        job.live(self,&original)?;let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;job.live(self,&original)?;
        let known=original.clone();let service=self.clone();let expires=match &job.operation{Operation::Detail {context,..}=>context.expires,Operation::List(_)=>Instant::now()+Duration::from_secs(300)};let deadline=job.deadline;
        let value=self.read("sticker_pack_projection",life,binding,move|db|{
            known.current(&service)?;
        if tokio::time::Instant::now()>=deadline||expires<=Instant::now(){return Err(Failure::Unavailable);}
            let value=match projected {
                Projection::List {items,issued}=>{let context=if known.flight.me.is_some()&&!issued.is_empty(){service.sticker_packs.lock().unwrap_or_else(|e|e.into_inner()).issue(Context {original:known.clone(),issued,expires})}else{None};json!({"accountId":known.flight.account,"items":items,"coverage":"prefix","packContext":context})},
                Projection::Detail {pack,items,issued}=>{let proof=Proof {original:known.clone(),source:Origin::Pack {id:pack.pack_id.clone()},issued,expires};
                    let preview=if known.flight.me.is_some()&&!proof.issued.is_empty(){service.sticker_favorites.lock().unwrap_or_else(|e|e.into_inner()).issue_preview(proof.clone())}else{None};
                    let send_context=if known.flight.me.is_some()&&known.flight.caps.has("stickers.send")&&service.sticker_ready&&!proof.issued.is_empty(){match send{Some((target,rows))=>{let reply=target.reply_to.as_ref().map(|r|r.row_key.parse::<i64>().map(|row|(r.message_id.as_str(),row)).map_err(|_|Failure::Invalid)).transpose()?;let current=ch_core::sticker_sends::Target::capture(db.conn(),&known.owner,&target.thread.chat_id,target.thread.topic_id.as_deref(),reply).map_err(|_|Failure::Conflict)?;
        if current!=rows{return Err(Failure::Conflict);}service.sticker_sends.lock().unwrap_or_else(|e|e.into_inner()).issue(proof,target,rows)},None=>None}}else{None};
                    json!({"accountId":known.flight.account,"pack":pack,"items":items,"coverage":"prefix","actionContext":null,"previewContext":preview,"sendContext":send_context})},
            };let value=bounded(value)?;known.current(&service)?;Ok(value)
        }).await?;
        #[cfg(test)] self.at("sticker_pack_projected");
        job.live(self,&original)?;Ok(value)
    }
}

#[cfg(test)]
#[path="sticker_packs_tests.rs"]
pub(super) mod tests;
