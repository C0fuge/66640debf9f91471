//! Exact addressed cache reads. No platform lookup, gap filling or ingest.
use super::*;

#[cfg(test)]
pub(super) type ReadCheckpoint = dyn Fn() + Send + Sync;

impl History {
    /// Open the exact stored message under the caller's original Accounts observation.
    ///
    /// The target and bounded neighbors are read from one SQLite snapshot. Kept
    /// tombstones follow `include_deleted`; scheduled rows are not ordinary history.
    /// Unlike a date jump, missing or foreign targets never select a nearby message.
    /// This read never calls Host, fills gaps, writes state or sends read receipts.
    pub async fn open_cached_message_owned(
        &self,
        ck: &ChatKey,
        message_id: &str,
        limit: u32,
        owner: &AccountStorageObservation,
    ) -> Result<Page> {
        if ck.account_id != owner.owner().account_id {
            return Err(HistoryError::UnknownAccount(ck.account_id.clone()));
        }
        if !(1..=100).contains(&limit) {
            return Err(ch_db::Error::Invalid("cached history limit must be between 1 and 100".into()).into());
        }
        // No ctx(ck), capabilities query or fresh observation capture is allowed
        // here: the supplied observation is the only original-owner authority.
        let mut ctx = Ctx {
            chat:ck.clone(),
            generation_captured:false,
            generation:None,
            owner: owner.clone(),
            plugin_id: owner.owner().plugin_id.clone(),
            caps: None,
            timestamp_run: None,
            serial: None,
        };
        self.active(&ctx)?;
        ctx.generation=self.capture_generation(&ctx).await?;
        ctx.generation_captured=true;
        let key = ck.clone();
        let id = message_id.to_owned();
        let original = owner.clone();
        let timestamp_only = ctx.timestamp_only();
        let page = self.read(&ctx, move |this, conn| {
            let tx = conn.unchecked_transaction().map_err(ch_db::Error::from)?;
            original.check(&tx).map_err(|error| owner::runtime(error, &key.account_id))?;
            let page = this.cached_message_window(&tx, &key, &id, limit, timestamp_only)?;
            original.check(&tx).map_err(|error| owner::runtime(error, &key.account_id))?;
            tx.commit().map_err(ch_db::Error::from)?;
            Ok(page)
        }).await?;
        self.page(&ctx, page)
    }

    fn cached_message_window(
        &self,
        conn: &rusqlite::Connection,
        ck: &ChatKey,
        message_id: &str,
        limit: u32,
        timestamp_only: bool,
    ) -> Result<Page> {
        let missing = || HistoryError::UnknownMessage(message_id.to_owned());
        let conv = store::cached_conversation(conn, &ck.account_id, &ck.chat_id, ck.topic())?
            .ok_or_else(missing)?;
        let target = ch_db::get_message(conn, conv, message_id)?
            .filter(|row| !row.is_scheduled
                && (self.0.cfg.include_deleted || row.deleted_at.is_none())
                && ck.topic().is_none_or(|topic| row.topic_id.as_deref() == Some(topic)))
            .ok_or_else(missing)?;
        let anchor = Key(target.sent_at, target.id);
        #[cfg(test)]
        {
            let checkpoint = lock(&self.0.cached_read_checkpoint).clone();
            if let Some(checkpoint) = checkpoint { checkpoint(); }
        }
        let store::CachedGapSides { containing, lower: lower_gap, upper: upper_gap } = if timestamp_only {
            store::CachedGapSides { containing: None, lower: None, upper: None }
        } else {
            store::cached_gap_sides(conn, conv, ck.topic_key(), anchor)?
        };
        if let Some(gap) = containing {
            // A sparse cached island inside one unresolved gap is still the exact
            // requested message. Do not imply contiguous neighbors across that
            // hole, invent/split a gap, or emit the same gap_id twice (UI row keys).
            return Ok(Page {
                items: vec![marker(&gap), Item::Message(Box::new(target))],
                more_older: true,
                more_newer: true,
                target: Some(message_id.to_owned()),
                timestamp_history: None,
                owner: None,
            generation: Some(ch_db::history_generation(conn,conv)?),
            });
        }
        let below = limit / 2;
        let above = limit - below - 1;
        let include_deleted = self.0.cfg.include_deleted;
        let mut older = store::rows_older(conn, conv, ck.topic(), Some(anchor),
            lower_gap.as_ref().map(|gap| gap.hi), below + 1, include_deleted)?;
        let mut newer = store::rows_newer(conn, conv, ck.topic(), anchor,
            upper_gap.as_ref().map(|gap| gap.lo), above + 1, include_deleted)?;
        let older_remain = older.len() > below as usize;
        let newer_remain = newer.len() > above as usize;
        older.truncate(below as usize);
        newer.truncate(above as usize);
        older.reverse();
        let reached_start = ch_db::get_history_state(conn, conv, ck.topic_key())?
            .is_some_and(|state| state.reached_start);
        let mut items = Vec::with_capacity(older.len() + newer.len() + 3);
        if !older_remain && let Some(gap) = &lower_gap { items.push(marker(gap)); }
        items.extend(older.into_iter().map(|row| Item::Message(Box::new(row))));
        items.push(Item::Message(Box::new(target)));
        items.extend(newer.into_iter().map(|row| Item::Message(Box::new(row))));
        if !newer_remain && let Some(gap) = &upper_gap { items.push(marker(gap)); }
        Ok(Page {
            items,
            more_older: older_remain || lower_gap.is_some() || timestamp_only || !reached_start,
            more_newer: newer_remain || upper_gap.is_some(),
            target: Some(message_id.to_owned()),
            timestamp_history: timestamp_only.then_some(TimestampHistory::Partial),
            owner: None,
            generation: Some(ch_db::history_generation(conn,conv)?),
        })
    }
}
