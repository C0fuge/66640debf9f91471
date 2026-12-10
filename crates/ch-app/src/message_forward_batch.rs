use super::*;

const MAX_BATCH: usize = 16;

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
enum Status {
    Sent,
    Refused,
    Unknown,
    NotAttempted,
}

impl Review {
    fn check_batch_source(&self, service: &Service, db: &Db) -> Result<()> {
        self.original.current(service)?;
        self.source.check(db)?;
        if ch_db::history_generation(db.conn(), self.generation.conversation_id)? != self.generation
        {
            return Err(Failure::Conflict);
        }
        eligible(db.conn(), self.generation.conversation_id, &self.message)?;
        let account = &self.thread.account_id;
        if self.expires <= Instant::now()
            || service.replies.replies.resolve(account, &self.message)? != self.original.owner
        {
            return Err(Failure::Conflict);
        }
        let owner = self.original.owner.owner();
        if !ch_db::get_account(db.conn(), account)?.is_some_and(|row| {
            row.enabled && row.plugin_id == owner.plugin_id && row.created_at == owner.created_at
        }) {
            return Err(Failure::Unavailable);
        }
        Ok(())
    }
}

impl ForwardTarget {
    fn check(&self, db: &Db, account: &str) -> Result<()> {
        self.recipient
            .fingerprint
            .check(db.conn(), account, &self.chat_id)?;
        let generation = &self.recipient.generation;
        if ch_db::history_generation(db.conn(), generation.conversation_id)? != *generation {
            return Err(Failure::Conflict);
        }
        Ok(())
    }
}

impl Service {
    pub(crate) async fn forward_to_chats(
        self: &Arc<Self>,
        thread: Thread,
        context: String,
        destinations: Vec<String>,
        caller: CancellationToken,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        if context.len() != 32
            || !context.bytes().all(|byte| byte.is_ascii_hexdigit())
            || !(1..=MAX_BATCH).contains(&destinations.len())
            || !destinations.iter().all(|chat| is_valid_id(chat))
            || destinations.iter().collect::<BTreeSet<_>>().len() != destinations.len()
        {
            return Err(Failure::Invalid);
        }
        let caller = caller.child_token();
        let _lifetime = caller.clone().drop_guard();
        self.admit(super::super::Job::Forward(Box::new(Job::Batch {
            thread,
            context,
            destinations,
            caller,
        })))
        .await
    }

    pub(super) async fn forward_batch(
        self: &Arc<Self>,
        thread: Thread,
        context: String,
        destinations: Vec<String>,
        caller: CancellationToken,
        life: Arc<Life>,
        entered: &AtomicBool,
    ) -> Result<Value> {
        if caller.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        let (review, targets) = {
            let mut reviews = self
                .forward_reviews
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            reviews.prune();
            let review = reviews.0.get(&context).ok_or(Failure::Conflict)?;
            if review.thread != thread {
                return Err(Failure::Invalid);
            }
            let targets = destinations
                .into_iter()
                .map(|chat_id| {
                    let recipient = review
                        .recipients
                        .get(&chat_id)
                        .ok_or(Failure::Invalid)?
                        .clone();
                    Ok(ForwardTarget { chat_id, recipient })
                })
                .collect::<Result<Vec<_>>>()?;
            let mut review = reviews.0.remove(&context).ok_or(Failure::Conflict)?;
            review.recipients.clear();
            (Arc::new(review), targets)
        };
        review.original.current(self)?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&review.original.owner)
            .await?;
        let expected = review.clone();
        let service = self.clone();
        let targets = self
            .read(
                "forward_batch_preflight",
                life.clone(),
                binding,
                move |db| {
                    expected.check_batch_source(&service, db)?;
                    for target in &targets {
                        target.check(db, &expected.thread.account_id)?;
                    }
                    Ok(targets)
                },
            )
            .await?;

        let mut items = Vec::with_capacity(targets.len());
        let mut stopped = false;
        for target in targets {
            let chat = target.chat_id.clone();
            let status = if stopped || caller.is_cancelled() && !items.is_empty() {
                Status::NotAttempted
            } else {
                if caller.is_cancelled() {
                    return Err(Failure::Unavailable);
                }
                entered.store(true, Ordering::SeqCst);
                let (result, published) = self
                    .forward_batch_target(review.clone(), target, &caller, life.clone())
                    .await;
                match result {
                    Ok(()) => Status::Sent,
                    Err(error) if !published && items.is_empty() => return Err(error),
                    Err(Failure::OutcomeUnknown) => Status::Unknown,
                    Err(_) => Status::Refused,
                }
            };
            stopped = !matches!(status, Status::Sent);
            items.push(json!({"chatId":chat,"status":status}));
        }
        Ok(json!({"items":items}))
    }

    async fn forward_batch_target(
        self: &Arc<Self>,
        review: Arc<Review>,
        target: ForwardTarget,
        caller: &CancellationToken,
        life: Arc<Life>,
    ) -> (Result<()>, bool) {
        let params = MessagesForwardParams {
            account_id: review.thread.account_id.clone(),
            from_chat_id: review.thread.chat_id.clone(),
            to_chat_id: target.chat_id.clone(),
            message_ids: vec![review.message.message_id.clone()],
            ..Default::default()
        };
        let service = Arc::downgrade(self);
        let source = review.clone();
        let exact_target = ForwardTarget {
            chat_id: target.chat_id.clone(),
            recipient: target.recipient.clone(),
        };
        let caller_live = caller.clone();
        let current = move |db: &Db| {
            !caller_live.is_cancelled()
                && service.upgrade().is_some_and(|service| {
                    source.check_batch_source(&service, db).is_ok()
                        && exact_target.check(db, &source.thread.account_id).is_ok()
                })
        };
        let cancel = review.original.connected.child_token();
        let call = self.core.forward_reviewed_message(
            &review.original.owner.owner().plugin_id,
            params,
            cancel.clone(),
            current,
        );
        tokio::pin!(call);
        let (result, published) = tokio::select! { biased;
            _ = self.stop.cancelled() => { cancel.cancel(); call.as_mut().await },
            _ = caller.cancelled() => { cancel.cancel(); call.as_mut().await },
            result = call.as_mut() => result,
        };
        let raw = match result {
            Ok(raw) if published => raw,
            Ok(_) => return (Err(Failure::Unavailable), false),
            Err(error) => {
                return (
                    Err(if published {
                        classify(error)
                    } else {
                        Failure::from(&error)
                    }),
                    published,
                );
            }
        };
        let result = self
            .finish_forward(
                review.thread.clone(),
                review.message.clone(),
                review.original.clone(),
                target,
                life,
                raw,
            )
            .await
            .map(|_| ());
        (result, published)
    }
}
