use crate::App;
use ch_db::rusqlite::{Connection, params};
use std::time::Duration;

impl App {
    /// Native-only aggregate. The renderer cannot fetch account counts through this seam.
    pub async fn tray_unread(&self) -> (u64, Option<Duration>) {
        let settings = self.tray_preferences();
        if !settings.unread_badge || self.core.storage_failed() || self.stop.is_cancelled() {
            return (0, None);
        }
        let directory = (self._lock.clone(), self._demo.clone());
        self.read(move |db| {
            let _directory = directory;
            let now = ch_db::now_millis();
            let (count, next_expiry) =
                unread(db.conn(), settings.count_muted, now).map_err(ch_db::Error::from)?;
            Ok((
                u64::from(count),
                next_expiry.map(|expiry| Duration::from_millis(expiry.saturating_sub(now) as u64)),
            ))
        })
        .await
        .unwrap_or_default()
    }
}

fn unread(
    conn: &Connection,
    count_muted: bool,
    now: i64,
) -> ch_db::rusqlite::Result<(u8, Option<i64>)> {
    // total() cannot overflow SQLite's integer accumulator. All values in
    // the displayed range are exact, and larger totals are displayed as 99+.
    conn.prepare_cached(
        "SELECT CAST(min(total(CASE WHEN ?1 OR coalesce(muted, 0) = 0 OR mute_until <= ?2
                                   THEN unread_count ELSE 0 END), 100) AS INTEGER),
                min(CASE WHEN NOT ?1 AND muted = 1 AND mute_until > ?2 THEN mute_until END)
         FROM conversation WHERE is_gone = 0 AND archived = 0 AND unread_count > 0",
    )?
    .query_row(params![count_muted, now], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_span_accounts_and_follow_legacy_archive_and_mute_rules() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation (account_id, archived, is_gone, muted, mute_until, unread_count);
             INSERT INTO conversation VALUES
             ('a',0,0,NULL,NULL,1), ('b',0,0,0,NULL,2), ('b',0,0,1,100,4),
             ('a',0,0,1,101,8), ('a',0,0,1,NULL,16), ('b',1,0,0,NULL,32),
             ('a',0,1,0,NULL,64), ('a',0,0,1,100,0);",
        ).unwrap();
        assert_eq!(unread(&conn, false, 99).unwrap(), (3, Some(100)));
        assert_eq!(unread(&conn, false, 100).unwrap(), (7, Some(101)));
        assert_eq!(unread(&conn, false, 101).unwrap(), (15, None));
        assert_eq!(unread(&conn, true, 99).unwrap(), (31, None));
        conn.execute(
            "INSERT INTO conversation VALUES ('a',0,0,0,NULL,?1), ('b',0,0,0,NULL,?1)",
            [i64::MAX],
        )
        .unwrap();
        assert_eq!(unread(&conn, false, 99).unwrap(), (100, Some(100)));
        assert_eq!(unread(&conn, true, 99).unwrap(), (100, None));
    }
}
