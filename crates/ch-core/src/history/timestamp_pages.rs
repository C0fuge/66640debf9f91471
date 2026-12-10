//! MAX presents bounded timestamp pages even where exact server coverage is unknown.
use super::*;
use ch_protocol::{
    Flag,
    common::is_valid_id,
    dto::{Direction, Message},
    methods::{HistorySampleBeforeParams, HistorySampleBeforeResult},
};
use std::collections::BTreeSet;

const SAMPLE: &str = "history.sample_before";
const MAX_SAMPLE: u32 = 100;

pub(super) struct TimestampWindow {
    pub(super) page: Page,
    cutoff: Option<Millis>,
    gap_id: Option<i64>,
}

#[derive(Clone, Copy)]
enum TimestampRead {
    Cache,
    Observed(Millis),
    EmptySample(Option<i64>),
}

impl Ctx {
    pub(super) fn timestamp_only(&self) -> bool {
        self.plugin_id == "max" && self.chat.topic().is_none()
    }

    fn can_sample(&self) -> bool {
        self.owner.owner().enabled
            && self
                .timestamp_run
                .as_ref()
                .is_some_and(|run| !run.is_cancelled())
            && self
                .caps
                .as_ref()
                .is_some_and(|caps| matches!(caps.get(SAMPLE), Some(Flag::Bool(true))))
    }
}

impl History {
    pub(super) async fn timestamp_window(
        &self,
        ctx: &Ctx,
        before: Option<Key>,
        limit: u32,
    ) -> Result<TimestampWindow> {
        self.timestamp_window_at(ctx, before, limit, TimestampRead::Cache)
            .await
    }

    async fn timestamp_window_at(
        &self,
        ctx: &Ctx,
        before: Option<Key>,
        limit: u32,
        read: TimestampRead,
    ) -> Result<TimestampWindow> {
        let key = ctx.chat.clone();
        let can_sample = ctx.can_sample();
        self.read(ctx, move |this, conn| {
            let conv = store::cached_conversation(conn, &key.account_id, &key.chat_id, None)?
                .ok_or_else(|| HistoryError::UnknownMessage(key.chat_id.clone()))?;
            let gap = if can_sample && !matches!(read, TimestampRead::Observed(_)) {
                let anchor = before.unwrap_or(Key(i64::MAX, i64::MAX));
                let skipped = match read {
                    TimestampRead::EmptySample(id) => id,
                    _ => None,
                };
                store::resolved_gaps(conn, conv, key.topic_key())?
                    .into_iter()
                    .filter(|gap| gap.lo < anchor && Some(gap.row.id) != skipped)
                    .max_by_key(|gap| gap.hi)
            } else {
                None
            };
            // Before sampling, a known gap stops the cache window at its upper
            // edge. After a successful sample, the exact observed oldest time
            // limits the next viewport. A separate older cache island cannot
            // advance the scroll anchor past the unobserved part of the gap.
            let floor = match read {
                TimestampRead::Observed(oldest) => Some(Key::at(oldest)),
                _ => gap.as_ref().map(|gap| gap.hi),
            };
            let mut rows = store::rows_older(
                conn,
                conv,
                None,
                before,
                floor,
                limit + 1,
                this.0.cfg.include_deleted,
            )?;
            let more_cached = rows.len() > limit as usize;
            rows.truncate(limit as usize);
            let cutoff = if let Some(before) = before.filter(|_| {
                can_sample && matches!(read, TimestampRead::Cache) && rows.len() < limit as usize
            }) {
                if let Some(gap) = &gap {
                    Some(before.0.min(gap.hi.0))
                } else {
                    Some(
                        store::oldest_platform(conn, conv, None)?
                            .map_or(before.0, |(oldest, _)| before.0.min(oldest.0)),
                    )
                }
            } else {
                None
            };
            rows.reverse();
            Ok(TimestampWindow {
                page: Page {
                    items: rows
                        .into_iter()
                        .map(|row| Item::Message(Box::new(row)))
                        .collect(),
                    more_older: more_cached
                        || can_sample && !matches!(read, TimestampRead::EmptySample(None)),
                    more_newer: before.is_some(),
                    timestamp_history: Some(TimestampHistory::Partial),
                    generation: Some(ch_db::history_generation(conn, conv)?),
                    ..Default::default()
                },
                cutoff,
                gap_id: gap.map(|gap| gap.row.id),
            })
        })
        .await
    }

    pub(super) async fn timestamp_older(
        &self,
        ctx: &Ctx,
        before: Option<Key>,
        limit: u32,
    ) -> Result<Page> {
        let window = self.timestamp_window(ctx, before, limit).await?;
        if !ctx.can_sample() {
            return Ok(window.page);
        }
        let cutoff = match (before, window.cutoff) {
            (None, _) if window.page.items.is_empty() => ch_db::now_millis(),
            (Some(_), Some(cutoff)) => cutoff,
            _ => return Ok(window.page),
        };
        let oldest = self
            .fetch_timestamp_page(ctx, cutoff, before.is_none())
            .await?;
        self.timestamp_current(ctx)?;
        let read = oldest.map_or(
            TimestampRead::EmptySample(window.gap_id),
            TimestampRead::Observed,
        );
        let mut page = self
            .timestamp_window_at(ctx, before, limit, read)
            .await?
            .page;
        // This is a viewport result, not a row in history_state. Refresh can
        // try again and an empty native page never proves the chat's start.
        if oldest.is_none() {
            page.more_older &= !page.items.is_empty();
            page.timestamp_history = Some(TimestampHistory::NoProgress);
        }
        Ok(page)
    }

    pub(super) async fn timestamp_newer(&self, ctx: &Ctx, after: Key, limit: u32) -> Result<Page> {
        let key = ctx.chat.clone();
        self.read(ctx, move |this, conn| {
            let conv = store::cached_conversation(conn, &key.account_id, &key.chat_id, None)?
                .ok_or_else(|| HistoryError::UnknownMessage(key.chat_id.clone()))?;
            let mut rows = store::rows_newer(
                conn,
                conv,
                None,
                after,
                None,
                limit + 1,
                this.0.cfg.include_deleted,
            )?;
            let more_newer = rows.len() > limit as usize;
            rows.truncate(limit as usize);
            Ok(Page {
                items: rows
                    .into_iter()
                    .map(|row| Item::Message(Box::new(row)))
                    .collect(),
                more_older: true,
                more_newer,
                timestamp_history: Some(TimestampHistory::Partial),
                generation: Some(ch_db::history_generation(conn, conv)?),
                ..Default::default()
            })
        })
        .await
    }

    fn timestamp_current(&self, ctx: &Ctx) -> Result<()> {
        self.active(ctx)?;
        let caps = self.0.api.capabilities(&ctx.plugin_id);
        if !ctx.can_sample()
            || !caps
                .as_ref()
                .zip(ctx.caps.as_ref())
                .is_some_and(|(current, original)| Arc::ptr_eq(current, original))
        {
            return Err(HistoryError::PluginNotRunning(ctx.plugin_id.clone()));
        }
        Ok(())
    }

    async fn fetch_timestamp_page(
        &self,
        ctx: &Ctx,
        cutoff: Millis,
        newest_window: bool,
    ) -> Result<Option<Millis>> {
        let Some(before_at) = Timestamp::from_unix_millis(cutoff).filter(|at| at.unix_millis() > 0)
        else {
            return Ok(None);
        };
        self.timestamp_current(ctx)?;
        let params = HistorySampleBeforeParams {
            account_id: ctx.chat.account_id.clone(),
            chat_id: ctx.chat.chat_id.clone(),
            before_at,
            limit: self.0.cfg.page_size.min(MAX_SAMPLE),
        };
        let run = ctx
            .timestamp_run
            .as_ref()
            .expect("checked timestamp interval");
        let res: HistorySampleBeforeResult = tokio::select! {
            biased;
            _ = run.cancelled() => return Err(HistoryError::PluginNotRunning(ctx.plugin_id.clone())),
            result = self.call(ctx, &ctx.chat.account_id, SAMPLE, &params, self.0.cfg.max_inline_flood_wait) => result?,
        };
        self.timestamp_current(ctx)?;
        if !valid_timestamp_page(&params, &res.messages) {
            return Err(HistoryError::Plugin(Arc::new(HostError::code(
                ErrorCode::Internal,
                "Invalid timestamp history page",
            ))));
        }
        let captured = ctx.clone();
        self.work(ctx, move |this, ingest, owner, stop| {
            this.timestamp_current(&captured)?;
            let db = ingest.db().conn();
            let ck = &captured.chat;
            let conv = store::cached_conversation(db, &ck.account_id, &ck.chat_id, None)?
                .ok_or_else(|| HistoryError::UnknownMessage(ck.chat_id.clone()))?;
            let mut new_rows = Vec::new();
            let mut oldest: Option<Millis> = None;
            for message in res.messages {
                if ch_db::history_message_suppressed(db, conv, &message.id, false)? {
                    continue;
                }
                let at = message.sent_at.unix_millis();
                if let Some(row) = ch_db::get_message(db, conv, &message.id)? {
                    // Duplicate source rows can advance a sample without
                    // rewriting an existing message. Count only those at the
                    // same time and visible under the original cache policy.
                    if row.sent_at != at
                        || row.topic_id.is_some()
                        || row.is_scheduled
                        || (!this.0.cfg.include_deleted && row.deleted_at.is_some())
                    {
                        continue;
                    }
                } else {
                    new_rows.push(message);
                }
                oldest = Some(oldest.map_or(at, |earliest| earliest.min(at)));
            }
            if new_rows.is_empty() {
                return Ok(oldest);
            }
            let (applied, ()) = ingest.apply_history_page_owned(
                &captured.plugin_id,
                &ck.account_id,
                &ck.chat_id,
                None,
                &new_rows,
                None,
                owner,
                stop,
                captured.generation.as_ref(),
                |conn, current_conv, _| {
                    // The original lease checks clear and account generation.
                    // Check the connected interval and conversation again at commit.
                    if this.timestamp_current(&captured).is_err()
                        || store::cached_conversation(conn, &ck.account_id, &ck.chat_id, None)?
                            != Some(current_conv)
                    {
                        return Err(ch_db::Error::Invalid(
                            "timestamp history owner changed".into(),
                        )
                        .into());
                    }
                    Ok(())
                },
            )?;
            if newest_window {
                this.publish(applied);
            } else if let Some(bus) = &this.0.bus {
                bus.publish_local("history_older_sample", applied);
            }
            Ok(oldest)
        })
        .await
    }
}

fn valid_timestamp_page(p: &HistorySampleBeforeParams, messages: &[Message]) -> bool {
    let mut ids = BTreeSet::new();
    messages.len() <= p.limit as usize
        && messages.iter().all(|message| {
            message.chat_id == p.chat_id
                && message.topic_id.is_none()
                && message.is_scheduled != Some(true)
                && matches!(message.direction, Direction::In | Direction::Out)
                && is_valid_id(&message.id)
                && !message.id.starts_with("local:")
                && message.sent_at < p.before_at
                && ids.insert(message.id.as_str())
        })
}
