//! Explicit poll sends on the captured account run and chat/topic.
use super::*;
use crate::polls::PollSettings;
use ch_core::{host::AccountPhase, sticker_sends::Target as SendTarget};
use ch_protocol::{
    dto::{Direction, Message},
    events::AccountState,
    methods::{PollsCreateParams, PollsCreateResult},
};
use std::sync::OnceLock;

pub(super) struct Job {
    thread: Thread,
    question: String,
    options: Vec<String>,
    settings: PollSettings,
    guard: Arc<tokio::sync::OwnedMutexGuard<()>>,
}

fn text(value: &str, chars: usize, bytes: usize) -> bool {
    !value.trim().is_empty()
        && value.len() <= bytes
        && value.chars().count() <= chars
        && !value.contains('\0')
}

fn option_limit(caps: &Capabilities) -> Option<usize> {
    use ch_protocol::capabilities::Flag;
    match caps.get("polls.create")? {
        Flag::Bool(true) => Some(10),
        Flag::Params(value) => match value.get("max_options") {
            None => Some(10),
            Some(max) => max.as_u64().filter(|v| *v >= 2).map(|v| v.min(10) as usize),
        },
        _ => None,
    }
}

fn supports(caps: &Capabilities, field: &str) -> bool {
    matches!(caps.get("polls.create"), Some(ch_protocol::Flag::Params(value))
        if value.get(field).and_then(Value::as_bool) == Some(true))
}

fn current(service: &Service, original: &metadata_actions::Original) -> Result<()> {
    original.live(service)?;
    let owner = original.owner.owner();
    let running = service
        .core
        .host()
        .account(&owner.plugin_id, &owner.account_id)
        .is_some_and(|state| {
            state.phase == AccountPhase::Running
                && state.state == AccountState::Connected
                && !state.reconnecting
                && state
                    .me
                    .as_ref()
                    .is_some_and(|me| Some(&me.id) == owner.me_user_id.as_ref())
        });
    if running {
        Ok(())
    } else {
        Err(Failure::Unavailable)
    }
}

fn destination(
    db: &Db,
    thread: &Thread,
    owner: &AccountStorageObservation,
) -> Result<(SendTarget, ch_db::HistoryGeneration)> {
    let row = Target::capture(db, thread)?;
    if !matches!(row.chat.kind.as_str(), "dm" | "group" | "channel")
        || (row.chat.is_forum == Some(true)) != thread.topic_id.is_some()
        || row.topic.as_ref().is_some_and(|topic| topic.hidden)
    {
        return Err(Failure::Unsupported);
    }
    let target = SendTarget::capture(
        db.conn(),
        owner,
        &thread.chat_id,
        thread.topic_id.as_deref(),
        None,
    )
    .map_err(|_| Failure::Conflict)?;
    Ok((target, row.generation))
}

fn confirmed(message: &Message, params: &PollsCreateParams) -> bool {
    is_valid_id(&message.id)
        && !message.id.starts_with("local:")
        && message.id != "0"
        && message.chat_id == params.chat_id
        && message.topic_id == params.topic_id
        && message.direction == Direction::Out
        && message.is_scheduled != Some(true)
        && message.forward_from.is_none()
        && message.media.is_none()
        && message.poll.as_ref().is_some_and(|poll| {
            poll.id
                .as_deref()
                .is_some_and(|id| is_valid_id(id) && id != "0")
                && !poll.closed
                && poll.quiz == params.quiz.unwrap_or(false)
                && poll.multiple == params.multiple.unwrap_or(false)
                && poll.anonymous == params.anonymous.unwrap_or(true)
                && poll.close_at.is_none()
                && poll.question == params.question
                && poll.solution.as_deref().is_none_or(|solution| {
                    solution == params.solution.as_deref().unwrap_or_default()
                })
                && poll
                    .options
                    .iter()
                    .map(|option| &option.text)
                    .eq(params.options.iter())
                && poll.options.iter().all(|option| is_valid_id(&option.id))
                && poll.options.iter().enumerate().all(|(index, option)| {
                    option.correct.is_none_or(|correct| {
                        correct == (params.correct_option == Some(index as u64))
                    })
                })
                && poll
                    .options
                    .iter()
                    .map(|option| &option.id)
                    .collect::<BTreeSet<_>>()
                    .len()
                    == poll.options.len()
        })
}

impl Service {
    pub(crate) async fn create_poll(
        self: &Arc<Self>,
        thread: Thread,
        question: String,
        options: Vec<String>,
        settings: PollSettings,
        guard: tokio::sync::OwnedMutexGuard<()>,
    ) -> Result<Value> {
        if !is_valid_id(&thread.account_id)
            || !is_valid_id(&thread.chat_id)
            || thread.chat_id.starts_with("local:")
            || thread
                .topic_id
                .as_ref()
                .is_some_and(|id| !is_valid_id(id) || id.starts_with("local:"))
            || !text(&question, 300, 512)
            || !(2..=10).contains(&options.len())
            || options.iter().any(|option| !text(option, 100, 256))
            || options
                .iter()
                .map(|option| option.trim())
                .collect::<BTreeSet<_>>()
                .len()
                != options.len()
            || settings.quiz.as_ref().is_some_and(|quiz| {
                settings.multiple
                    || quiz.correct_option >= options.len() as u64
                    || quiz.solution.as_ref().is_some_and(|solution| {
                        !text(solution, 200, 800) || solution.matches('\n').count() > 2
                    })
            })
        {
            return Err(Failure::Invalid);
        }
        self.admit(super::Job::CreatePoll(Box::new(Job {
            thread,
            question,
            options,
            settings,
            guard: Arc::new(guard),
        })))
        .await
    }

    pub(super) async fn create_poll_work(
        self: &Arc<Self>,
        job: Job,
        life: Arc<Life>,
    ) -> Result<Value> {
        let entered = Arc::new(OnceLock::new());
        let account = job.thread.account_id.clone();
        let result = match AssertUnwindSafe(self.send_poll(job, life, entered.clone()))
            .catch_unwind()
            .await
        {
            Ok(value) => value,
            Err(_) if entered.get().is_some() => Err(Failure::OutcomeUnknown),
            Err(_) => Err(Failure::Internal),
        };
        if result.is_ok() || matches!(result, Err(Failure::OutcomeUnknown)) {
            crate::events::notify(&self.changes, &account);
        }
        result
    }

    async fn send_poll(
        self: &Arc<Self>,
        job: Job,
        life: Arc<Life>,
        entered: Arc<OnceLock<i64>>,
    ) -> Result<Value> {
        let Job {
            thread,
            question,
            options,
            settings,
            guard,
        } = job;
        let owner = self
            .core
            .accounts()
            .storage_observation_for(&thread.account_id)
            .await?;
        let plugin = owner.owner().plugin_id.clone();
        let run = self
            .core
            .host()
            .running_account_token(&plugin, &thread.account_id)
            .ok_or(Failure::Unavailable)?;
        let caps = self
            .core
            .host()
            .plugin_state(&plugin)
            .and_then(|state| state.capabilities().cloned())
            .ok_or(Failure::Unavailable)?;
        if options.len() > option_limit(&caps).ok_or(Failure::Unsupported)?
            || thread.topic_id.is_some() && !caps.has("topics")
            || settings.multiple && !supports(&caps, "multiple")
            || !settings.anonymous && !supports(&caps, "anonymous")
            || settings.quiz.is_some() && !supports(&caps, "quiz")
        {
            return Err(Failure::Unsupported);
        }
        let mut original = metadata_actions::Original {
            owner,
            run,
            caps,
            required: vec![],
        };
        let params = PollsCreateParams {
            account_id: thread.account_id.clone(),
            chat_id: thread.chat_id.clone(),
            topic_id: thread.topic_id.clone(),
            question,
            options,
            anonymous: Some(settings.anonymous),
            multiple: settings.multiple.then_some(true),
            quiz: settings.quiz.as_ref().map(|_| true),
            correct_option: settings.quiz.as_ref().map(|quiz| quiz.correct_option),
            solution: settings.quiz.and_then(|quiz| quiz.solution),
            ..Default::default()
        };
        let wire = serde_json::to_value(&params).map_err(|_| Failure::Invalid)?;
        original.requiring("polls.create", wire.clone())?;
        current(self, &original)?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&original.owner)
            .await?;
        let origin = original.clone();
        let service = self.clone();
        let scope = thread.clone();
        let captured_guard = guard.clone();
        let (target, history) = self
            .read(
                "create_poll_destination",
                life.clone(),
                binding,
                move |db| {
                    let _guard = captured_guard;
                    current(&service, &origin)?;
                    let captured = destination(db, &scope, &origin.owner)?;
                    current(&service, &origin)?;
                    Ok(captured)
                },
            )
            .await?;
        current(self, &original)?;
        let cancel = original.run.child_token();
        let call = self.core.host().call_raw_tracked(
            &plugin,
            "polls.create",
            wire,
            Some(cancel.clone()),
            Some(entered.clone()),
        );
        tokio::pin!(call);
        let raw = tokio::select! { biased;
            _ = self.stop.cancelled() => { cancel.cancel(); call.as_mut().await },
            result = call.as_mut() => result,
        }
        .map_err(|error| {
            if entered.get().is_some() {
                Failure::OutcomeUnknown
            } else {
                Failure::from(&error)
            }
        })?;
        current(self, &original).map_err(|_| Failure::OutcomeUnknown)?;
        if serde_json::to_vec(&raw)
            .map_err(|_| Failure::OutcomeUnknown)?
            .len()
            > 128 * 1024
        {
            return Err(Failure::OutcomeUnknown);
        }
        let PollsCreateResult { message } =
            serde_json::from_value(raw).map_err(|_| Failure::OutcomeUnknown)?;
        if !confirmed(&message, &params) {
            return Err(Failure::OutcomeUnknown);
        }
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&original.owner)
            .await
            .map_err(|_| Failure::OutcomeUnknown)?;
        let service = self.clone();
        let applied = self
            .core
            .managed_proofs()
            .with_transaction(move |full| {
                let (_life, _guard) = (life, guard);
                current(&service, &original)?;
                let tx = full.transaction();
                ch_db::check_history_generation(tx, &history)?;
                let applied = full
                    .apply_confirmed_poll(&original.owner, &binding, &target, &message)
                    .map_err(|_| Failure::OutcomeUnknown)?;
                current(&service, &original)?;
                Ok::<_, Failure>(applied)
            })
            .await
            .map_err(|_| Failure::OutcomeUnknown)?
            .map_err(|_| Failure::OutcomeUnknown)?;
        self.core.bus().publish_local("poll_create", applied);
        Ok(Value::Null)
    }
}
