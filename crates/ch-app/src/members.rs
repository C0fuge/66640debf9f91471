//! Safe group membership observations; no member or cached-message authority.
use super::*;
use ch_protocol::methods::{MemberFilter,MembersListParams,MembersListResult};

impl Service {
    pub(crate) async fn list_members(self:&Arc<Self>,thread:Thread,filter:MemberFilter,limit:u32,cursor:Option<String>)->Result<Value> {
        if !is_valid_id(&thread.account_id) || !is_valid_id(&thread.chat_id) || thread.topic_id.is_some()
            || !filter.is_known() || !(1..=100).contains(&limit)
            || cursor.as_ref().is_some_and(|value|value.is_empty() || value.len()>4096) {return Err(Failure::Invalid);}
        self.admit(Job::Members {thread,filter,limit,cursor}).await
    }
    pub(super) async fn members_work(&self,thread:Thread,filter:MemberFilter,limit:u32,cursor:Option<String>,life:Arc<Life>)->Result<Value> {
        let owner=self.core.accounts().storage_observation_for(&thread.account_id).await?;
        let plugin=owner.owner().plugin_id.clone();
        let caps=self.core.host().plugin_state(&plugin).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        if !caps.has("members") {return Err(Failure::Unsupported);}
        let run=self.core.host().running_account_token(&plugin,&thread.account_id).ok_or(Failure::Unavailable)?;
        self.live(&owner,&run,&caps,"members")?;
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;
        let scope=thread.clone();let target=self.read("members_capture",life.clone(),binding,move|db| {
            let target=Target::capture(db,&scope)?;
            if !matches!(target.chat.kind.as_str(),"group"|"channel") {return Err(Failure::Unsupported);}
            Ok(target)
        }).await?;
        self.live(&owner,&run,&caps,"members")?;
        let params=MembersListParams {account_id:thread.account_id.clone(),chat_id:thread.chat_id.clone(),
            query:None,filter:Some(filter.clone()),limit,cursor};
        let mut params=serde_json::to_value(params).map_err(|_|Failure::Internal)?;
        params["query"]=Value::Null;
        let raw=self.call_read(&plugin,"members.list",params,&run).await?;
        #[cfg(test)] self.at("members_reply");
        self.live(&owner,&run,&caps,"members")?;
        let page:MembersListResult=serde_json::from_value(raw).map_err(|_|Failure::Internal)?;
        if page.members.len()>limit as usize || page.next_cursor.as_ref().is_some_and(|value|value.is_empty() || value.len()>4096) {return Err(Failure::Internal);}
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;let scope=thread.clone();
        let value=self.read("members_projection",life,binding,move|db| {
            target.check(db,&scope)?;let mut ids=BTreeSet::new();let mut items=Vec::with_capacity(page.members.len());
            for member in page.members {
                let user=member.user;
                if !is_valid_id(&user.id) || user.id.starts_with("local:") || !ids.insert(user.id.clone()) || !member.role.is_known() {
                    return Err(Failure::Internal);
                }
                items.push(json!({"userId":user.id,"role":member.role,"displayName":user.display_name,
                    "firstName":user.first_name,"lastName":user.last_name,"username":user.username,
                    "isBot":user.is_bot,"isContact":user.is_contact,"rank":member.rank,
                    "joinedAt":member.joined_at.map(|time|time.unix_millis().to_string())}));
            }
            Ok(json!({"thread":scope,"filter":filter,"items":items,"nextCursor":page.next_cursor,
                "total":page.total.map(|total|total.to_string())}))
        }).await?;
        self.live(&owner,&run,&caps,"members")?;Ok(value)
    }
}

#[cfg(test)]
#[path="members_tests.rs"]
mod tests;
