//! Absence-only original-owner insertion. This is deliberately separate from
//! unrestricted upsert: an independently discovered row is never this attempt's.
use super::*;
use crate::host::JoinedGroupObservation;

pub(crate) struct InsertedRow {
    pub id:i64,
    pub born:Millis,
    pub kind:String,
}
fn changed()->IngestError {ch_db::Error::Invalid("original new group changed".into()).into()}

impl Ingest {
    pub(crate) fn apply_joined_group_owned(&self,observed:&JoinedGroupObservation,binding:&crate::runtime::AccountStorageBinding,check:&(dyn Fn()->bool+Send+Sync))->Result<(Applied,InsertedRow)> {
        let owner=observed.storage();
        let account=&owner.owner().account_id;
        self.local_tx(account,"local.group_joined",|conn,out,now| {
            let authority=||->Result<()> {
                if !observed.live() || !check() || binding.is_revoked() || binding.observation()!=*owner {return Err(changed());}
                owner.check(conn).map_err(|_|changed())?;
                let actual=self.check_account(conn,&owner.owner().plugin_id,account)?;
                if !actual.enabled || actual.me_user_id.as_deref()!=Some(observed.origin.self_id()) {return Err(changed());}
                Ok(())
            };
            authority()?;
            if ch_db::get_conversation(conn,account,&observed.conversation.id)?.is_some() {return Err(changed());}
            // Same ordinary path filter/merge/defaults, inside the SAME writer
            // transaction immediately after the absence check. No upsert branch.
            let c=&observed.conversation;
            if c.draft.is_some() || c.ext.is_some() {return Err(changed());}
            let mut clean=c.clone();
            self.filter_path(account,&mut clean.avatar_path,out);
            let mut row=merge::new_conversation(account,&clean.id,clean.kind.as_str(),now);
            merge::merge_conversation(&mut row,&clean);
            let id=ch_db::insert_conversation(conn,&row)?;
            if let Some(folders)=&clean.folder_ids {ch_db::set_chat_platform_folders(conn,account,&clean.id,folders)?;}
            let actual=ch_db::get_conversation_by_id(conn,id)?.ok_or_else(changed)?;
            if actual.account_id!=*account || actual.chat_id!=clean.id || actual.kind!=row.kind || actual.created_at!=row.created_at {return Err(changed());}
            authority()?;
            out.push(Change::ConversationUpserted {chat_id:clean.id.clone(),created:true});
            Ok(InsertedRow {id,born:actual.created_at,kind:actual.kind})
        })
    }
}
