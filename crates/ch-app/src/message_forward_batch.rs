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
    fn check_attribution(&self, drop_author: bool) -> Result<()> {
        if drop_author && !self.original.can_drop_author() {
            return Err(Failure::Unsupported);
        }
        Ok(())
    }

    fn check_batch_owner(&self, service: &Service, db: &Db, drop_author: bool) -> Result<()> {
        self.original.current(service)?;
        self.check_attribution(drop_author)?;
        if self.expires <= Instant::now() {
            return Err(Failure::Conflict);
        }
        let owner = self.original.owner.owner();
        if !ch_db::get_account(db.conn(), &self.thread.account_id)?.is_some_and(|row| {
            row.enabled && row.plugin_id == owner.plugin_id && row.created_at == owner.created_at
        }) {
            return Err(Failure::Unavailable);
        }
        Ok(())
    }
}

impl ReviewedSource {
    fn check(&self, service: &Service, db: &Db, owner: &AccountStorageObservation) -> Result<()> {
        self.source.check(db)?;
        if ch_db::history_generation(db.conn(), self.generation.conversation_id)? != self.generation
        {
            return Err(Failure::Conflict);
        }
        eligible(
            db.conn(),
            self.generation.conversation_id,
            &self.message,
            None,
        )?;
        if service
            .replies
            .replies
            .resolve(&owner.owner().account_id, &self.message)?
            != *owner
        {
            return Err(Failure::Conflict);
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
        drop_author: bool,
        message_count: Option<u8>,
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
        self.admit(super::super::Job::Forward(Box::new(Job::Batch(Batch {
            thread,
            context,
            destinations,
            drop_author,
            message_count,
            caller,
        }))))
        .await
    }

    pub(super) async fn forward_batch(
        self: &Arc<Self>,
        batch: Batch,
        life: Arc<Life>,
        entered: &AtomicBool,
    ) -> Result<Value> {
        let Batch {
            thread,
            context,
            destinations,
            drop_author,
            message_count,
            caller,
        } = &batch;
        let drop_author = *drop_author;
        if caller.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        let (review, targets) = {
            let mut reviews = self
                .forward_reviews
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            reviews.prune();
            let review = reviews.0.get(context).ok_or(Failure::Conflict)?;
            if review.thread != *thread
                || review.sources.len() != message_count.map_or(1, usize::from)
            {
                return Err(Failure::Invalid);
            }
            let targets = destinations
                .iter()
                .map(|chat_id| {
                    let recipient = review
                        .recipients
                        .get(chat_id)
                        .ok_or(Failure::Invalid)?
                        .clone();
                    Ok(ForwardTarget {
                        chat_id: chat_id.clone(),
                        recipient,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            review.check_attribution(drop_author)?;
            let mut review = reviews.0.remove(context).ok_or(Failure::Conflict)?;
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
                    expected.check_batch_owner(&service, db, drop_author)?;
                    for source in &expected.sources {
                        source.check(&service, db, &expected.original.owner)?;
                    }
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
            let mut acknowledged = BTreeSet::new();
            let mut status = Status::NotAttempted;
            if !stopped {
                for source_index in 0..review.sources.len() {
                    let no_prefix = items.is_empty() && acknowledged.is_empty();
                    if caller.is_cancelled() {
                        if no_prefix {
                            return Err(Failure::Unavailable);
                        }
                        status = Status::NotAttempted;
                        break;
                    }
                    entered.store(true, Ordering::SeqCst);
                    let (result, published) = self
                        .forward_batch_target(
                            &review,
                            &target,
                            source_index,
                            &batch,
                            life.clone(),
                            &acknowledged,
                        )
                        .await;
                    status = match result {
                        Ok(id) => {
                            acknowledged.insert(id);
                            Status::Sent
                        }
                        Err(error) if !published && no_prefix => return Err(error),
                        Err(_)
                            if !published && caller.is_cancelled() && message_count.is_some() =>
                        {
                            Status::NotAttempted
                        }
                        Err(Failure::OutcomeUnknown) => Status::Unknown,
                        Err(_) => Status::Refused,
                    };
                    if !matches!(status, Status::Sent) {
                        break;
                    }
                }
            }
            stopped = !matches!(status, Status::Sent);
            let mut item = json!({"chatId":target.chat_id,"status":status});
            if message_count.is_some() {
                item["forwarded"] = json!(acknowledged.len());
            }
            items.push(item);
        }
        Ok(json!({"items":items}))
    }

    async fn forward_batch_target(
        self: &Arc<Self>,
        review: &Arc<Review>,
        target: &ForwardTarget,
        source_index: usize,
        batch: &Batch,
        life: Arc<Life>,
        acknowledged: &BTreeSet<String>,
    ) -> (Result<String>, bool) {
        let drop_author = batch.drop_author;
        let caller = &batch.caller;
        let message = &review.sources[source_index].message;
        let params = MessagesForwardParams {
            account_id: review.thread.account_id.clone(),
            from_chat_id: review.thread.chat_id.clone(),
            to_chat_id: target.chat_id.clone(),
            message_ids: vec![message.message_id.clone()],
            drop_author: drop_author.then_some(true),
            ..Default::default()
        };
        let service = Arc::downgrade(self);
        let checked = review.clone();
        let exact_target = target.clone();
        let caller_live = caller.clone();
        let current = move |db: &Db| {
            !caller_live.is_cancelled()
                && service.upgrade().is_some_and(|service| {
                    checked.check_batch_owner(&service, db, drop_author).is_ok()
                        && checked.sources[source_index]
                            .check(&service, db, &checked.original.owner)
                            .is_ok()
                        && exact_target.check(db, &checked.thread.account_id).is_ok()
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
        let forwarded = match acknowledged_forward(&review.thread, message, target, raw) {
            Ok(forwarded) => forwarded,
            Err(error) => return (Err(error), published),
        };
        if acknowledged.contains(&forwarded.id)
            || target.chat_id == review.thread.chat_id
                && review
                    .sources
                    .iter()
                    .any(|source| source.message.message_id == forwarded.id)
        {
            return (Err(Failure::OutcomeUnknown), published);
        }
        let id = forwarded.id.clone();
        let result = self
            .finish_forward(review.original.clone(), target.clone(), life, forwarded)
            .await
            .map(|()| id);
        (result, published)
    }
}
