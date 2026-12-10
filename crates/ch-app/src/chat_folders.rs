//! Bounded reusable folder-cache contexts and explicit-only partial matching.
use super::*;
use ch_core::ingest::{FolderSnapshot,folder_snapshot};
use ch_protocol::{dto::{FolderKind,FolderMatching,FolderIncludeKind},events::AccountState,methods::{FoldersListParams,FoldersListResult}};
use ch_core::host::AccountPhase;
use std::{collections::BTreeMap,time::{Duration,Instant}};

const DEADLINE:Duration=Duration::from_secs(60);
const TTL:Duration=Duration::from_secs(300);
fn lock<T>(mutex:&Mutex<T>)->std::sync::MutexGuard<'_,T> {mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
#[derive(Clone)]
struct Context {owner:AccountStorageObservation,revision:[u8;32],expires:Instant}
#[derive(Default)]
pub(super) struct Contexts(BTreeMap<String,Context>);
impl Contexts {
    pub(super) fn clear(&mut self) {self.0.clear();}
    fn prune(&mut self) {let now=Instant::now();self.0.retain(|_,value|value.expires>now&&!value.owner.is_revoked());}
    fn resolve(&mut self,account:&str,token:&str)->Result<Context> {
        self.prune();self.0.get(token).filter(|value|value.owner.owner().account_id==account).cloned().ok_or(Failure::Conflict)
    }
    fn issue(&mut self,owner:AccountStorageObservation,revision:[u8;32])->Option<String> {
        self.prune();
        if let Some((token,_))=self.0.iter().find(|(_,value)|value.owner==owner&&value.revision==revision) {return Some(token.clone());}
        if self.0.len()>=128 {return None;}
        let mut bytes=[0u8;16];getrandom::fill(&mut bytes).ok()?;
        let token=bytes.iter().map(|byte|format!("{byte:02x}")).collect::<String>();if self.0.contains_key(&token) {return None;}
        self.0.insert(token.clone(),Context {owner,revision,expires:Instant::now()+TTL});Some(token)
    }
}
#[derive(Clone)]
struct Remote {owner:AccountStorageObservation,run:CancellationToken,caps:Arc<Capabilities>,me:Option<String>,scope:Option<Arc<folder_management::Scope>>}
impl Remote {
    fn capture(service:&Service,context:&Context)->Result<Self> {
        let owner=context.owner.clone();let plugin=&owner.owner().plugin_id;let account=&owner.owner().account_id;
        let info=service.core.host().account(plugin,account).ok_or(Failure::Unavailable)?;
        let caps=service.core.host().plugin_state(plugin).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        let run=service.core.host().running_account_token(plugin,account).ok_or(Failure::Unavailable)?;
        let me=info.me.map(|me|me.id).filter(|id|is_valid_id(id)).ok_or(Failure::Unavailable)?;
        let value=Self {owner,run,caps,me:Some(me),scope:None};value.check(service)?;Ok(value)
    }
    fn check(&self,service:&Service)->Result<()> {
        if self.scope.as_ref().is_some_and(|scope|!scope.live()) {return Err(Failure::Conflict);}
        cached_live(service,&self.owner)?;if self.run.is_cancelled() {return Err(Failure::Unavailable);}
        if !self.caps.has("folders")||!self.caps.has("folders.matching") {return Err(Failure::Unsupported);}
        let owner=self.owner.owner();let info=service.core.host().account(&owner.plugin_id,&owner.account_id).ok_or(Failure::Unavailable)?;
        if info.phase!=AccountPhase::Running||info.state!=AccountState::Connected||info.reconnecting
            ||info.me.map(|me|me.id)!=self.me||!service.core.host().plugin_state(&owner.plugin_id).and_then(|state|state.capabilities().cloned()).is_some_and(|caps|Arc::ptr_eq(&caps,&self.caps)) {return Err(Failure::Conflict);}Ok(())
    }
}
fn cached_live(service:&Service,owner:&AccountStorageObservation)->Result<()> {
    if service.core.storage_failed() {return Err(Failure::StorageUnavailable);}
    if service.stop.is_cancelled()||owner.is_revoked() {return Err(Failure::Unavailable);}Ok(())
}
fn deadline_live(deadline:tokio::time::Instant)->Result<()> {if tokio::time::Instant::now()>=deadline {Err(Failure::Unavailable)}else{Ok(())}}
fn context_current(context:&Context,snapshot:&FolderSnapshot)->Result<()> {
    if context.expires<=Instant::now()||context.owner.is_revoked()||context.revision!=snapshot.revision {Err(Failure::Conflict)}else{Ok(())}
}
fn known_semantics(row:&ch_db::FolderRow,snapshot:&FolderSnapshot)->Result<()> {
    if row.matching==FolderMatching::Telegram {
        match row.kind {
            FolderKind::Default if row.folder_id!="0"||!row.title.is_empty()||row.emoticon.is_some()||row.rules.is_some()||row.is_shared!=Some(false)
                ||snapshot.explicit.iter().any(|(id,_,_)|id==&row.folder_id)=>return Err(Failure::Unsupported),
            FolderKind::Custom|FolderKind::Chatlist if row.folder_id=="0"=>return Err(Failure::Unsupported),
            _=>{},
        }
    }
    Ok(())
}
fn summaries(account:&str,snapshot:&FolderSnapshot,status:&str,context:Option<String>)->Result<Value> {
    for row in &snapshot.rows {known_semantics(row,snapshot)?;}
    let items=snapshot.rows.iter().map(|row|json!({"folderId":row.folder_id,"title":row.title,"emoticon":row.emoticon,"position":row.position.map(|position|position.to_string()),"kind":row.kind,"matching":row.matching,"isShared":row.is_shared})).collect::<Vec<_>>();
    let mut value=json!({"accountId":account,"context":context,"status":status,"items":items});
    // Reserve the actual issued token even when checking before registry issue.
    let actual=value["context"].take();value["context"]=json!("0".repeat(32));
    if serde_json::to_vec(&value).map_err(|_|Failure::Internal)?.len()>256*1024 {return Err(Failure::Unsupported);}
    value["context"]=actual;Ok(value)
}

fn max_folder_filters(db: &Db, row: &ch_db::FolderRow) -> Result<Option<Vec<u64>>> {
    let Some(raw) = row.ext.as_ref().and_then(|ext| ext.get("max")).and_then(|max| max.get("filters")) else {
        return Ok(None);
    };
    if row.kind != FolderKind::Custom || row.matching != FolderMatching::Generic
        || !ch_db::get_account(db.conn(), &row.account_id)?.is_some_and(|account| account.plugin_id == "max") {
        return Err(Failure::Unsupported);
    }
    let filters = raw.as_array().filter(|filters| (1..=15).contains(&filters.len())).ok_or(Failure::Unsupported)?;
    let filters = filters.iter().map(|filter| filter.as_u64().filter(|id| *id <= 14).ok_or(Failure::Unsupported))
        .collect::<Result<Vec<_>>>()?;
    if !filters.windows(2).all(|pair| pair[0] < pair[1]) { return Err(Failure::Unsupported); }
    Ok(Some(filters))
}

fn max_folder_match(db: &Db, chat: &ConversationRow, filters: &[u64], now: i64) -> Result<Option<bool>> {
    if chat.parent_chat_id.is_some() || !chat.chat_id.parse::<i64>().is_ok_and(|id| id.to_string() == chat.chat_id)
        || !matches!(chat.kind.as_str(), "dm" | "group" | "channel") {
        return Ok(Some(false));
    }
    let dialog = chat.kind == "dm";
    let saved = dialog && chat.chat_id == "0";
    let bots = chat.ext.as_ref().and_then(|ext| ext.get("max")).and_then(|max| max.get("has_bots")).and_then(Value::as_bool);
    let unread = match (chat.unread_count, chat.marked_unread) {
        (count, _) if count > 0 => Some(true),
        (_, Some(true)) => Some(true),
        (0, Some(false)) => Some(false),
        _ => None,
    };
    let muted = chat.muted.map(|muted| muted && chat.mute_until.is_none_or(|until| until > now));
    let mut has_category = false;
    let mut category_matches = false;
    let mut category_unknown = false;
    let mut state_unknown = false;
    for filter in filters {
        let category = match filter {
            2 => Some(Some(chat.kind == "channel")),
            3 => Some(Some(chat.kind == "group")),
            4 => Some(Some(dialog)),
            8 | 9 if !dialog || saved || bots == Some(true) => Some(Some(false)),
            8 | 9 => {
                let contact = match (bots, chat.peer_user_id.as_deref()) {
                    (Some(false), Some(peer)) => ch_db::get_handle(db.conn(), &chat.account_id, peer)?.and_then(|row| row.is_contact),
                    _ => None,
                };
                Some(contact.map(|contact| contact == (*filter == 8)))
            }
            10 if !dialog || saved => Some(Some(false)),
            10 => Some(bots),
            _ => None,
        };
        if let Some(matches) = category {
            has_category = true;
            category_matches |= matches == Some(true);
            category_unknown |= matches.is_none();
        } else {
            let matches = match filter {
                0 => unread,
                1 => unread.map(|unread| !unread),
                7 => muted,
                11 => muted.map(|muted| !muted),
                12 => chat.marked_unread,
                _ => None, // Owner, administrator, organization and mention evidence is unavailable.
            };
            if matches == Some(false) { return Ok(Some(false)); }
            state_unknown |= matches.is_none();
        }
    }
    if has_category && !category_matches && !category_unknown { return Ok(Some(false)); }
    if state_unknown || has_category && !category_matches { return Ok(None); }
    Ok(Some(true))
}

fn membership(db:&Db,account:&str,folder:&str,context:&str,query:&str,snapshot:&FolderSnapshot,check:impl Fn(bool)->Result<()>)->Result<Value> {
    let row=snapshot.rows.iter().find(|row|row.folder_id==folder).ok_or(Failure::Missing)?;known_semantics(row,snapshot)?;
    if !matches!(row.kind,FolderKind::Custom|FolderKind::Default|FolderKind::Chatlist)||!matches!(row.matching,FolderMatching::Generic|FolderMatching::Telegram) {return Err(Failure::Unsupported);}
    if row.matching==FolderMatching::Generic
        && row.ext.as_ref().and_then(|ext|ext.get("max")).and_then(|max|max.get("membership_supported")).and_then(Value::as_bool)==Some(false) {
        return Err(Failure::Unsupported);
    }
    let rules=row.rules.as_ref();
    if rules.is_some_and(|rules|rules.include_kinds.as_ref().is_some_and(|kinds|kinds.iter().any(|kind|!matches!(kind,FolderIncludeKind::Contacts|FolderIncludeKind::NonContacts|FolderIncludeKind::Groups|FolderIncludeKind::Channels|FolderIncludeKind::Bots)))) {return Err(Failure::Unsupported);}
    let telegram=row.matching==FolderMatching::Telegram;
    let default=row.kind==FolderKind::Default;
    if default&&!telegram {return Err(Failure::Unsupported);}
    let dynamic=rules.is_some_and(|rules|rules.include_kinds.as_ref().is_some_and(|kinds|!kinds.is_empty()));
    if !telegram&&rules.is_some_and(|rules|dynamic||rules.exclude_muted||rules.exclude_read||rules.exclude_archived) {return Err(Failure::Unsupported);}
    let max_filters=max_folder_filters(db,row)?;
    if max_filters.is_some() && rules.is_some_and(|r| r.exclude_chat_ids.as_ref().is_some_and(|ids| !ids.is_empty())) {return Err(Failure::Unsupported);}
    let excludes=rules.and_then(|rules|rules.exclude_chat_ids.as_ref()).into_iter().flatten().cloned().collect::<BTreeSet<_>>();
    let pins=rules.and_then(|rules|rules.pinned_chat_ids.as_ref()).cloned().unwrap_or_default();
    let native_explicit=telegram||max_filters.is_some();
    if !native_explicit {
        let (refs,bytes):(i64,i64)=db.conn().query_row("SELECT count(*),COALESCE(sum(length(CAST(account_id AS BLOB))+length(CAST(chat_id AS BLOB))),0) FROM folder_chat WHERE folder_account_id=?1 AND folder_id=?2",[account,folder],|row|Ok((row.get(0)?,row.get(1)?))).map_err(ch_db::Error::from)?;
        if refs>16384||bytes>1024*1024 {return Err(Failure::Unsupported);}
    }
    let mut explicit=if native_explicit {
        if snapshot.explicit.iter().any(|(id,peer,_)|id==folder&&peer!=account) {return Err(Failure::Unsupported);}
        snapshot.explicit.iter().filter(|(id,peer,_)|id==folder&&peer==account).map(|(_,_,chat)|chat.clone()).collect::<BTreeSet<_>>()
    }else{
        let union=ch_db::folder_members(db.conn(),account,folder)?;
        if union.iter().any(|(peer,chat)|peer!=account||!is_valid_id(chat)) {return Err(Failure::Unsupported);}
        union.into_iter().map(|(_,chat)|chat).collect()
    };
    if native_explicit&&!default {explicit.extend(pins.iter().cloned());}explicit.retain(|id|!excludes.contains(id));
    let mut missing=0usize;
    if !default {for id in &explicit {check(false)?;if ch_db::get_conversation(db.conn(),account,id)?.is_none_or(|chat|chat.is_gone) {missing+=1;}}}
    let envelope=serde_json::to_vec(&json!({"accountId":account,"folderId":folder,"context":context,"query":query,"items":[],"stats":{"known":u64::MAX.to_string(),"unknown":u64::MAX.to_string(),"missingExplicit":u64::MAX.to_string()},"truncated":false})).map_err(|_|Failure::Internal)?.len();
    let term=query.trim().to_lowercase();let mut items=Vec::new();let mut truncated=false;let mut bytes=envelope;let mut total=0usize;let mut unknown=0usize;
    let now=ch_db::now_millis();
    {let mut visit=|chat:ConversationRow|->Result<()> {
        check(true)?;
        let included=if default {Some(!chat.archived)}
            else if excludes.contains(&chat.chat_id) {Some(false)}
            else if explicit.contains(&chat.chat_id) {Some(true)}
            else if let Some(filters)=&max_filters {max_folder_match(db,&chat,filters,now)?}
            else if telegram&&dynamic {None}
            else {Some(false)};
        if included!=Some(true) {
            if included.is_none() {unknown+=1;}
            return Ok(());
        }
        total+=1;
        if !term.is_empty()&&!chat.title.as_deref().unwrap_or(&chat.chat_id).to_lowercase().contains(&term)&&!chat.last_message_preview.as_ref().is_some_and(|preview|preview.to_lowercase().contains(&term)) {return Ok(());}
        if truncated {return Ok(());}
        let pinned = !default && pins.contains(&chat.chat_id);
        let value = json!({"chat": projection::cached_chat(db.conn(), chat)?, "folderPinned": pinned});
        let size=serde_json::to_vec(&value).map_err(|_|Failure::Internal)?.len();
        // Include actual escaped query/IDs/envelope, commas and worst-case stats.
        if items.len()>=200||bytes+size+1>1024*1024 {truncated=true;return Ok(());}
        bytes+=size+1;items.push(value);Ok(())
    };
    let mut pinned_seen=BTreeSet::new();
    if !default {for id in &pins {check(false)?;if pinned_seen.insert(id.as_str())&&let Some(chat)=ch_db::get_conversation(db.conn(),account,id)?.filter(|chat|!chat.is_gone) {visit(chat)?;}}}
    // Stream the full cached candidate set for honest pre-query stats without
    // materializing an unbounded Vec of conversations. Each row shares this TX.
    let mut statement=db.conn().prepare("SELECT id,chat_id FROM conversation WHERE account_id=?1 AND is_gone=0 ORDER BY COALESCE(pinned,0) DESC,pin_order,last_message_at DESC,id DESC").map_err(ch_db::Error::from)?;
    let mut candidates=statement.query([account]).map_err(ch_db::Error::from)?;
    while let Some(row)=candidates.next().map_err(ch_db::Error::from)? {
        check(false)?;let id:i64=row.get(0).map_err(ch_db::Error::from)?;let chat_id:String=row.get(1).map_err(ch_db::Error::from)?;
        if pinned_seen.contains(chat_id.as_str()) {continue;}
        let chat=ch_db::get_conversation_by_id(db.conn(),id)?.ok_or(Failure::Conflict)?;visit(chat)?;
    }
    }
    let value=json!({"accountId":account,"folderId":folder,"context":context,"query":query,"items":items,"stats":{"known":total.to_string(),"unknown":unknown.to_string(),"missingExplicit":missing.to_string()},"truncated":truncated});
    if serde_json::to_vec(&value).map_err(|_|Failure::Internal)?.len()>1024*1024 {return Err(Failure::Unsupported);}Ok(value)
}
enum Intent {List {account:String},Chats {account:String,folder:String,token:String,query:String},Refresh {context:Box<Context>,remote:Box<Remote>}}
pub(super) struct FolderJob {intent:Intent,deadline:tokio::time::Instant,guard:Option<Arc<folder_management::Guard>>}
impl FolderJob {
    pub(super) fn admit(mut self,service:&Service)->Result<Self> {
        if let Intent::Refresh {remote,..}=&mut self.intent {
            let guard=folder_management::admit_refresh(service,&remote.owner.owner().account_id)?;
            remote.scope=Some(guard.scope());self.guard=Some(guard);
        }
        Ok(self)
    }
}
impl Service {
    pub(crate) async fn list_chat_folders(self:&Arc<Self>,account:String)->Result<Value> {
        if !is_valid_id(&account) {return Err(Failure::Invalid);}self.admit(Job::Folders(Box::new(FolderJob {intent:Intent::List {account},deadline:tokio::time::Instant::now()+DEADLINE,guard:None}))).await
    }
    pub(crate) async fn list_folder_chats(self:&Arc<Self>,account:String,folder:String,token:String,query:String)->Result<Value> {
        if !is_valid_id(&account)||!is_valid_id(&folder)||token.is_empty()||token.len()>4096||query.len()>4096 {return Err(Failure::Invalid);}
        self.admit(Job::Folders(Box::new(FolderJob {intent:Intent::Chats {account,folder,token,query},deadline:tokio::time::Instant::now()+DEADLINE,guard:None}))).await
    }
    pub(crate) async fn refresh_chat_folders(self:&Arc<Self>,account:String,token:String,admission:&crate::RequestAdmission)->Result<Value> {
        self.admit_folder_rules_sibling(&account,admission);
        if !is_valid_id(&account)||token.is_empty()||token.len()>4096 {return Err(Failure::Invalid);}
        let context=lock(&self.folder_contexts).resolve(&account,&token)?;let remote=Remote::capture(self,&context)?;
        self.admit(Job::Folders(Box::new(FolderJob {intent:Intent::Refresh {context:Box::new(context),remote:Box::new(remote)},deadline:tokio::time::Instant::now()+DEADLINE,guard:None}))).await
    }
    pub(super) async fn folders_work(self:&Arc<Self>,job:FolderJob,life:Arc<Life>)->Result<Value> {
        let _actual=life.clone();let _guard=job.guard.clone();deadline_live(job.deadline)?;
        match job.intent {
            Intent::List {account}=>{
                let owner=self.core.accounts().storage_observation_for(&account).await?;cached_live(self,&owner)?;deadline_live(job.deadline)?;
                let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;
                let original=owner.clone();let service=self.clone();let deadline=job.deadline;
                let value=self.read_with_enabled("folders_cache",life,binding,false,move|db| {
                    cached_live(&service,&original)?;deadline_live(deadline)?;let snapshot=folder_snapshot(db.conn(),&account)?;
                    let mut value=summaries(&account,&snapshot,"cached",None)?;
                    value["context"]=json!(lock(&service.folder_contexts).issue(original.clone(),snapshot.revision));cached_live(&service,&original)?;deadline_live(deadline)?;Ok(value)
                }).await?;cached_live(self,&owner)?;deadline_live(job.deadline)?;Ok(value)
            },
            Intent::Chats {account,folder,token,query}=>{
                let context=lock(&self.folder_contexts).resolve(&account,&token)?;cached_live(self,&context.owner)?;
                let binding=self.core.accounts().storage_binding_for_observation(&context.owner).await?;
                let original=context.owner.clone();let expires=context.expires;let service=self.clone();let deadline=job.deadline;
                let value=self.read_with_enabled("folders_membership",life,binding,false,move|db| {
                    cached_live(&service,&context.owner)?;deadline_live(deadline)?;let snapshot=folder_snapshot(db.conn(),&account)?;context_current(&context,&snapshot)?;
                    #[cfg(test)] service.at("folders_membership_snapshot");
                    let value=membership(db,&account,&folder,&token,&query,&snapshot,|_row| {
                        #[cfg(test)] if _row {service.at("folders_membership_row");}
                        cached_live(&service,&context.owner)?;deadline_live(deadline)?;if context.expires<=Instant::now() {return Err(Failure::Conflict);}Ok(())})?;context_current(&context,&snapshot)?;cached_live(&service,&context.owner)?;deadline_live(deadline)?;Ok(value)
                }).await?;cached_live(self,&original)?;deadline_live(job.deadline)?;if expires<=Instant::now() {return Err(Failure::Conflict);}Ok(value)
            },
            Intent::Refresh {context,remote}=>self.refresh_folders_work(*context,*remote,job.deadline,life).await,
        }
    }
    async fn refresh_folders_work(self:&Arc<Self>,context:Context,remote:Remote,deadline:tokio::time::Instant,life:Arc<Life>)->Result<Value> {
        remote.check(self)?;let expires=context.expires;if expires<=Instant::now() {return Err(Failure::Conflict);}
        let binding=self.core.accounts().storage_binding_for_observation(&remote.owner).await?;
        let expected=context.clone();let service=self.clone();let flight=remote.clone();
        self.read("folders_capture",life.clone(),binding,move|db| {flight.check(&service)?;deadline_live(deadline)?;context_current(&expected,&folder_snapshot(db.conn(),&expected.owner.owner().account_id)?)?;Ok(())}).await?;
        remote.check(self)?;deadline_live(deadline)?;if expires<=Instant::now() {return Err(Failure::Conflict);}
        let owner=remote.owner.owner();let cancel=remote.run.child_token();let params=serde_json::to_value(FoldersListParams {account_id:owner.account_id.clone()}).map_err(|_|Failure::Internal)?;
        let call=self.core.host().call_raw(&owner.plugin_id,"folders.list",params,Some(cancel.clone()));tokio::pin!(call);
        let raw=tokio::select! {biased;_=self.stop.cancelled()=>{cancel.cancel();call.as_mut().await},_=tokio::time::sleep_until(deadline)=>{cancel.cancel();call.as_mut().await},value=call.as_mut()=>value};
        #[cfg(test)] self.at("folders_reply");
        remote.check(self)?;deadline_live(deadline)?;let raw=raw.map_err(|error|Failure::from(&error))?;
        if serde_json::to_vec(&raw).map_err(|_|Failure::Internal)?.len()>1024*1024 {return Err(Failure::Unsupported);}
        let page:FoldersListResult=serde_json::from_value(raw).map_err(|_|Failure::Internal)?;
        ch_core::ingest::validate_folder_definitions(&page.folders).map_err(|_|Failure::Unsupported)?;
        let safe=page.folders.iter().map(|folder|json!({"folderId":folder.id,"title":folder.title,"emoticon":folder.emoticon,"position":folder.position.map(|position|position.to_string()),"kind":folder.kind,"matching":folder.matching,"isShared":folder.is_shared})).collect::<Vec<_>>();
        if serde_json::to_vec(&json!({"accountId":owner.account_id,"context":"0".repeat(32),"status":"refreshed","items":safe})).map_err(|_|Failure::Internal)?.len()>256*1024 {return Err(Failure::Unsupported);}
        let binding=self.core.accounts().storage_binding_for_observation(&remote.owner).await?;remote.check(self)?;deadline_live(deadline)?;
        let service=self.clone();let flight=remote.clone();let expected=context.revision;let bus=self.core.bus().clone();let writer_life=life.clone();
        let snapshot=self.core.ingest().with_ingest(move|ingest| {
            let (_life,_binding)=(writer_life,binding);
            let (applied,snapshot)=ingest.apply_folders_snapshot_owned(&flight.owner,&service.stop,&expected,&page.folders,|_conn| {
                #[cfg(test)] service.at("folders_writer_check");
                flight.check(&service).map_err(|_|ch_db::Error::Invalid("folder read generation changed".into()))?;
                deadline_live(deadline).map_err(|_|ch_db::Error::Invalid("folder read deadline elapsed".into()))?;
                if expires<=Instant::now() {return Err(ch_db::Error::Invalid("folder cache context expired".into()).into());}Ok(())
            }).map_err(|_|Failure::Conflict)?;
            bus.publish_local("folder-picker",applied);Ok::<_,Failure>(snapshot)
        }).await??;
        remote.check(self)?;deadline_live(deadline)?;
        if expires<=Instant::now() {return Err(Failure::Conflict);}
        let binding=self.core.accounts().storage_binding_for_observation(&remote.owner).await?;remote.check(self)?;
        let service=self.clone();let flight=remote.clone();let materialized=snapshot.revision;
        let value=self.read("folders_projection",life,binding,move|db| {
            flight.check(&service)?;deadline_live(deadline)?;if expires<=Instant::now() {return Err(Failure::Conflict);}
            let current=folder_snapshot(db.conn(),&flight.owner.owner().account_id)?;
            if current.revision!=materialized {return Err(Failure::Conflict);}
            let mut value=summaries(&flight.owner.owner().account_id,&current,"refreshed",None)?;
            value["context"]=json!(lock(&service.folder_contexts).issue(flight.owner.clone(),current.revision));
            flight.check(&service)?;deadline_live(deadline)?;Ok(value)
        }).await?;
        remote.check(self)?;deadline_live(deadline)?;Ok(value)
    }
}

#[cfg(test)]
#[path="chat_folders_tests.rs"]
mod tests;
