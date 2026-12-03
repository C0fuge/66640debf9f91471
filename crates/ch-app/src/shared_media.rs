//! Exact shared-media discovery using the existing owned remote-read pool.
use super::*;
use ch_protocol::methods::{MediaSearchKind,MediaSearchParams,MediaSearchResult};

fn supports(caps:&Capabilities,kind:&MediaSearchKind)->bool {
    let Some(Ok(params))=caps.params::<ch_protocol::capabilities::MediaSearchParams>("media.search") else {return false;};
    match params.kinds {
        Some(kinds)=>kinds.iter().any(|item|item.is_known() && item==kind),
        None=>matches!(kind,MediaSearchKind::Photo|MediaSearchKind::Video|MediaSearchKind::Music
            |MediaSearchKind::Voice|MediaSearchKind::Document|MediaSearchKind::Link),
    }
}
impl Service {
    pub(crate) async fn search_media(self:&Arc<Self>,thread:Thread,kind:MediaSearchKind,query:Option<String>,limit:u32,cursor:Option<String>)->Result<Value> {
        if !is_valid_id(&thread.account_id) || !is_valid_id(&thread.chat_id)
            || thread.topic_id.as_deref().is_some_and(|id|!is_valid_id(id)) || !kind.is_known()
            || query.as_ref().is_some_and(|value|value.len()>8192) || !(1..=100).contains(&limit)
            || cursor.as_ref().is_some_and(|value|value.is_empty() || value.len()>4096) {return Err(Failure::Invalid);}
        self.admit(Job::Media {thread,kind,query,limit,cursor}).await
    }
    pub(super) async fn media_work(&self,thread:Thread,kind:MediaSearchKind,query:Option<String>,limit:u32,cursor:Option<String>,life:Arc<Life>)->Result<Value> {
        let _request_life=life.clone();
        let owner=self.core.accounts().storage_observation_for(&thread.account_id).await?;
        let plugin=owner.owner().plugin_id.clone();
        let caps=self.core.host().plugin_state(&plugin).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        if !supports(&caps,&kind) {return Err(Failure::Unsupported);}
        let run=self.core.host().running_account_token(&plugin,&thread.account_id).ok_or(Failure::Unavailable)?;
        self.live(&owner,&run,&caps,"media.search")?;
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;
        let scope=thread.clone();let target=self.read("media_capture",life.clone(),binding,move|db|Target::capture(db,&scope)).await?;
        self.live(&owner,&run,&caps,"media.search")?;
        let params=MediaSearchParams {account_id:thread.account_id.clone(),chat_id:thread.chat_id.clone(),topic_id:thread.topic_id.clone(),
            kind:kind.clone(),query:query.clone(),limit,cursor:cursor.clone()};
        let mut params=serde_json::to_value(params).map_err(|_|Failure::Invalid)?;
        // Required App nullable observations retain their literal representation.
        params["query"]=json!(query);params["cursor"]=json!(cursor);
        let raw=self.call_read(&plugin,"media.search",params,&run).await?;
        #[cfg(test)] self.at("media_reply");
        self.live(&owner,&run,&caps,"media.search")?;
        let page:MediaSearchResult=serde_json::from_value(raw).map_err(|_|Failure::Internal)?;
        if page.messages.len()>limit as usize || page.next_cursor.as_ref().is_some_and(|value|value.is_empty() || value.len()>4096) {return Err(Failure::Internal);}
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;let scope=thread.clone();
        let lease=self.history.projection_lease(&owner).await?;let generations=vec![target.generation.clone()];
        let (value,capture)=self.read("media_projection",life.clone(),binding,move|db| {
            lease.check_generation(db.conn(),&target.generation)?;target.check(db,&scope)?;
            let items=previews(&scope,filter_cleared(db,target.chat.id,page.messages)?)?;
            let capture=cache_search::preview_rows(db,&scope,&items)?;
            lease.check_generation(db.conn(),&target.generation)?;
            Ok((json!({"historyGeneration":projection::generation(&target.generation),"thread":scope,"kind":kind,"query":query,"items":items,"nextCursor":page.next_cursor}),capture))
        }).await?;
        self.validate_history_projection(&owner,generations,life).await?;
        self.issue_preview_context(cache_search::PreviewOrigin {owner,run,caps,capability:"media.search"},&thread,value,capture)
    }
}

#[cfg(test)]
#[path="shared_media_tests.rs"]
mod tests;
