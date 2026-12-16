use super::*;
use ch_core::managed_stage::manifest::RecordingReply;

impl crate::App {
    pub(crate) async fn enqueue_recording(
        &self,
        thread: Thread,
        session: String,
        stage: String,
        selection: Option<crate::replies::Selection>,
        kind: RecordingKind,
    ) -> Result<Value> {
        let recording_reply = match selection {
            Some(selection) => {
                let owner = self
                    .text_admissions
                    .replies
                    .resolve(&thread.account_id, &selection)?;
                let binding = self
                    .core
                    .accounts()
                    .storage_binding_for_observation(&owner)
                    .await?;
                let row = selection.row_key.parse().map_err(|_| Failure::Invalid)?;
                let scope = fs::Scope {
                    account: thread.account_id.clone(),
                    plugin: owner.owner().plugin_id.clone(),
                    account_created: owner.owner().created_at,
                    chat: thread.chat_id.clone(),
                    topic: thread.topic_id.clone(),
                };
                Some(
                    self.read(move |db| {
                        let conn = db.conn();
                        if binding.is_revoked()
                            || !ch_db::get_account(conn, &scope.account)?.is_some_and(|row| {
                                row.created_at == scope.account_created
                                    && row.plugin_id == scope.plugin
                            })
                        {
                            return Err(Failure::Conflict);
                        }
                        let exact =
                            RecordingReply::capture(conn, &scope, row, &selection.message_id)?
                                .ok_or(Failure::Conflict)?;
                        if binding.is_revoked() {
                            return Err(Failure::Conflict);
                        }
                        Ok(exact)
                    })
                    .await?,
                )
            }
            None => None,
        };
        let intent = fs::Intent {
            caption: String::new(),
            as_file: false,
            spoiler: false,
            silent: false,
            schedule_at: None,
            recording_reply,
        };
        self.ingress
            .send_intent(thread, session, stage, intent, Some(kind))
            .await
    }
}
