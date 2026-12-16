use crate::{
    App,
    events::Invalidation,
    wire::{Failure, Result, Thread},
};
use ch_db::rusqlite::Connection;
use ch_protocol::common::is_valid_id;
use serde_json::{Value, json};

fn remote_id(id: &str) -> bool {
    is_valid_id(id) && !id.starts_with("local:")
}

fn dm_scope(conn: &Connection, thread: &Thread) -> Result<Option<(String, String)>> {
    if !remote_id(&thread.account_id) || !remote_id(&thread.chat_id) || thread.topic_id.is_some() {
        return Err(Failure::Invalid);
    }
    if !crate::preferences::track_last_seen(conn) {
        return Ok(None);
    }
    let Some(chat) = ch_db::get_conversation(conn, &thread.account_id, &thread.chat_id)?
        .filter(|chat| chat.kind == "dm" && !chat.is_gone && !chat.is_self_chat)
    else {
        return Ok(None);
    };
    let Some(user_id) = chat.peer_user_id.filter(|id| remote_id(id)) else {
        return Ok(None);
    };
    let Some(account) = ch_db::get_account(conn, &thread.account_id)? else {
        return Ok(None);
    };
    if account.me_user_id.as_deref() == Some(&user_id) {
        return Ok(None);
    }
    let incarnation = ch_db::history_generation(conn, chat.id)?
        .incarnation
        .to_string();
    Ok(Some((user_id, incarnation)))
}

impl App {
    pub(crate) async fn get_local_activity(&self, thread: Thread) -> Result<Value> {
        self.read(move |db| {
            let snapshot = db
                .conn()
                .unchecked_transaction()
                .map_err(ch_db::Error::from)?;
            let Some((user_id, incarnation)) = dm_scope(&snapshot, &thread)? else {
                return Ok(Value::Null);
            };
            let status = ch_db::get_handle(&snapshot, &thread.account_id, &user_id)?
                .and_then(|handle| handle.status)
                .map(|status| {
                    json!({"state":status.state.as_str(),
                    "lastSeenAt":status.last_seen_at.map(|at|at.unix_millis().to_string()),
                    "until":status.until.map(|at|at.unix_millis().to_string())})
                });
            let rows = ch_db::list_local_activity(
                &snapshot,
                &thread.account_id,
                &user_id,
                ch_db::now_millis(),
            )?;
            let entries: Vec<_> = rows
                .into_iter()
                .map(|(at, kind)| json!({"at":at.to_string(), "kind":kind}))
                .collect();
            Ok(
                json!({"thread":thread, "userId":user_id, "incarnation":incarnation,
                "status":status, "entries":entries}),
            )
        })
        .await
    }

    pub(crate) async fn clear_local_activity(
        &self,
        thread: Thread,
        user_id: String,
        incarnation: String,
    ) -> Result<Value> {
        if !remote_id(&user_id) || incarnation.len() > 19 {
            return Err(Failure::Invalid);
        }
        let directory = (self._lock.clone(), self._demo.clone());
        let changes = self.changes.clone();
        self.core
            .ingest()
            .with_ingest(move |ingest| {
                let _directory = directory;
                let tx = ingest.db().transaction()?;
                if dm_scope(&tx, &thread)? != Some((user_id.clone(), incarnation)) {
                    return Err(Failure::Conflict);
                }
                let changed = ch_db::clear_local_activity(&tx, &thread.account_id, &user_id)?;
                tx.commit().map_err(ch_db::Error::from)?;
                if changed {
                    let _ = changes.send(Invalidation::LocalActivityChanged {
                        account_id: thread.account_id,
                        user_id,
                    });
                }
                Ok(Value::Null)
            })
            .await?
    }
}
