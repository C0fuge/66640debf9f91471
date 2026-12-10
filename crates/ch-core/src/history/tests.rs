//! History service against a scripted platform (no plugin process).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use crate::history::{
    ChatKey, History, HistoryConfig, HistoryError, Item, PluginApi, SharedIngest,
};
use crate::host::HostError;
use crate::runtime::{Core, CoreConfig, NewAccount};
use crate::host::MemorySecretStore;
use ch_protocol::capabilities::Capabilities;
use ch_protocol::dto::Message;
use ch_protocol::{ErrorObject, Event, Timestamp};
use serde_json::{Value, json};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const BASE: i64 = 1_767_225_600_000; // 2026-01-01T00:00:00Z
const MIN: i64 = 60_000;

fn at(i: usize) -> i64 {
    BASE + i as i64 * MIN
}

fn mid(i: usize) -> String {
    format!("m{i:04}")
}

fn message(chat: &str, i: usize) -> Message {
    serde_json::from_value(json!({
        "id": mid(i),
        "chat_id": chat,
        "direction": "in",
        "sent_at": Timestamp::from_unix_millis(at(i)).unwrap(),
        "text": format!("message {i}"),
    }))
    .unwrap()
}

/// A platform with one chat `c1` whose messages are `m0000..` one minute apart. `visible`
/// controls how many exist "now" (the chat grows while the app is offline).
struct Platform {
    caps: Arc<Capabilities>,
    visible: Mutex<usize>,
    calls: Mutex<Vec<(String, Value, Instant)>>,
    floods: Mutex<VecDeque<(String, u64)>>,
    delay: Mutex<Duration>,
}

impl Platform {
    fn new(total: usize, caps: &[&str]) -> Arc<Self> {
        let mut c = Capabilities::new();
        for k in caps {
            c.enable(k);
        }
        Arc::new(Self {
            caps: Arc::new(c),

            visible: Mutex::new(total),
            calls: Mutex::default(),
            floods: Mutex::default(),
            delay: Mutex::new(Duration::ZERO),
        })
    }

    fn calls(&self, method: &str) -> Vec<Value> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _, _)| m == method)
            .map(|(_, p, _)| p.clone())
            .collect()
    }

    fn call_times(&self, method: &str) -> Vec<Instant> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _, _)| m == method)
            .map(|(_, _, t)| *t)
            .collect()
    }

    fn flood_next(&self, method: &str, seconds: u64) {
        self.floods
            .lock()
            .unwrap()
            .push_back((method.to_owned(), seconds));
    }

    fn index(&self, id: &str) -> usize {
        id[1..].parse().unwrap()
    }

    fn page(&self, lo: usize, hi: usize, newest_first: bool) -> Vec<Message> {
        let mut v: Vec<Message> = (lo..hi).map(|i| message("c1", i)).collect();
        if newest_first {
            v.reverse();
        }
        v
    }

    fn answer(&self, method: &str, p: &Value) -> Value {
        let n = *self.visible.lock().unwrap();
        let limit = p["limit"].as_u64().unwrap() as usize;
        let cursor = p["cursor"].as_str().map(|c| c.parse::<usize>().unwrap());
        match method {
            // cursor = exclusive upper index; pages go older.
            "messages.fetch_recent" => {
                let hi = cursor.unwrap_or(n).min(n);
                let lo = hi.saturating_sub(limit);
                let mut r = json!({"messages": self.page(lo, hi, true)});
                if lo > 0 {
                    r["next_cursor"] = json!(lo.to_string());
                }
                r
            }
            // cursor = start index; pages go newer, oldest first.
            "history.fill_gap" => {
                let start = cursor
                    .unwrap_or_else(|| self.index(p["after_message_id"].as_str().unwrap()) + 1);
                let end_bound = p["before_message_id"].as_str().map_or(n, |b| self.index(b));
                let end = (start + limit).min(end_bound);
                let mut r = json!({"messages": self.page(start, end, false)});
                if end < end_bound {
                    r["next_cursor"] = json!(end.to_string());
                }
                r
            }
            "history.around" => {
                let ts: Timestamp = serde_json::from_value(p["at"].clone()).unwrap();
                let t = ts.unix_millis();
                let i = (0..n).find(|&i| at(i) >= t).unwrap_or(n);
                let lo = i.saturating_sub(limit / 2);
                let hi = (i + limit / 2).min(n);
                let mut r = json!({"messages": self.page(lo, hi, true)});
                if lo > 0 {
                    r["older_cursor"] = json!(lo.to_string());
                }
                if hi < n {
                    r["newer_cursor"] = json!(hi.to_string());
                }
                r
            }
            other => panic!("unexpected method {other}"),
        }
    }
}

#[async_trait]
impl PluginApi for Platform {
    fn capabilities(&self, plugin_id: &str) -> Option<Arc<Capabilities>> {
        assert_eq!(plugin_id, "fake");
        Some(self.caps.clone())
    }

    async fn call(&self, _plugin: &str, method: &str, params: Value) -> Result<Value, HostError> {
        // Respect capabilities like the host does.
        let cap = match method {
            "history.fill_gap" => Some("history.fill_gap"),
            "history.around" => Some("history.jump_to_date"),
            _ => None,
        };
        if let Some(c) = cap {
            assert!(self.caps.has(c), "{method} called without capability {c}");
        }
        self.calls
            .lock()
            .unwrap()
            .push((method.to_owned(), params.clone(), Instant::now()));
        let delay = *self.delay.lock().unwrap();
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        let flood = {
            let mut f = self.floods.lock().unwrap();
            match f.front() {
                Some((m, _)) if m == method => f.pop_front().map(|(_, s)| s),
                _ => None,
            }
        };
        if let Some(s) = flood {
            return Err(HostError::rpc(ErrorObject::flood_wait(s)));
        }
        Ok(self.answer(method, &params))
    }
}

struct Fixture {
    core: Core,
    ingest: SharedIngest,
    _temp: tempfile::TempDir,
}
impl std::ops::Deref for Fixture {
    type Target = SharedIngest;
    fn deref(&self) -> &Self::Target { &self.ingest }
}

async fn shared_ingest() -> Fixture {
    shared_ingest_for("fake").await
}

async fn shared_ingest_for(plugin_id: &str) -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let plugin = temp.path().join("plugins").join(plugin_id);
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("plugin.json"), json!({
        "id":plugin_id,"name":"Synthetic history","version":"0.0.1","api_version":"1.2.0",
        "entry":["python3","-B","-c","pass"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]
    }).to_string()).unwrap();
    let mut config = CoreConfig::new(temp.path(), Arc::new(MemorySecretStore::new()));
    config.autostart = false;
    let core = Core::open(config).await.unwrap();
    core.accounts().add(NewAccount::new(plugin_id).id("acc").no_start()).await.unwrap();
    #[cfg(target_os="linux")]
    core.drain_initial_references_for_test().await;
    let ingest = core.ingest().shared_ingest();
    Fixture { core, ingest, _temp:temp }
}

struct TimestampPlatform {
    caps: Arc<Capabilities>,
    connected: CancellationToken,
    sample: Mutex<VecDeque<Vec<Message>>>,
    cutoffs: Mutex<Vec<Timestamp>>,
    hold: bool,
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

impl TimestampPlatform {
    fn new(sample: Vec<Vec<Message>>, hold: bool) -> Arc<Self> {
        let mut caps = Capabilities::new();
        caps.enable("history.sample_before");
        Arc::new(Self {
            caps: Arc::new(caps),
            connected: CancellationToken::new(),
            sample: Mutex::new(sample.into()),
            cutoffs: Mutex::default(),
            hold,
            entered: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        })
    }

    fn cutoffs(&self) -> Vec<i64> {
        self.cutoffs.lock().unwrap().iter().map(|t| t.unix_millis()).collect()
    }
}

#[async_trait]
impl PluginApi for TimestampPlatform {
    fn capabilities(&self, plugin: &str) -> Option<Arc<Capabilities>> {
        assert_eq!(plugin, "max");
        Some(self.caps.clone())
    }

    fn connected_interval(&self, plugin: &str, account: &str) -> Option<CancellationToken> {
        assert_eq!((plugin, account), ("max", "acc"));
        Some(self.connected.child_token())
    }

    async fn call(&self, plugin: &str, method: &str, params: Value) -> Result<Value, HostError> {
        assert_eq!(plugin, "max");
        assert_eq!(params["account_id"], "acc");
        assert_eq!(params["chat_id"], "c1");
        assert!(params.get("cursor").is_none());
        match method {
            "messages.fetch_recent" => Ok(json!({
                "messages": [numeric_message(22), numeric_message(21), numeric_message(20)],
                "next_cursor": "max-recent-v1:fixture"
            })),
            "history.sample_before" => {
                assert_eq!(params["limit"], 3);
                let before: Timestamp = serde_json::from_value(params["before_at"].clone()).unwrap();
                self.cutoffs.lock().unwrap().push(before);
                if self.hold {
                    self.entered.notify_one();
                    self.release.notified().await;
                }
                let rows = self.sample.lock().unwrap().pop_front().expect("bounded scripted sample");
                Ok(json!({"messages":rows}))
            }
            other => panic!("unexpected timestamp-history method {other}"),
        }
    }
}

fn seed_max(fixture: &Fixture) {
    let event = Event::from_params("messages.upsert",
        json!({"account_id":"acc","messages":[numeric_message(10), numeric_message(11)]}))
        .unwrap().unwrap();
    fixture.lock().unwrap().apply("max",event).unwrap();
}

#[tokio::test]
async fn max_older_scroll_inserts_novel_timestamp_pages_and_keeps_durable_gap_and_cursor() {
    use super::TimestampHistory;
    let fixture = shared_ingest_for("max").await;
    seed_max(&fixture);
    let mut existing = numeric_message(11);
    existing.text = Some("untrusted overlapping edit".into());
    let mut tied = numeric_message(18);
    tied.sent_at = numeric_message(19).sent_at;
    let api = TimestampPlatform::new(vec![
        vec![numeric_message(19), tied],
        vec![numeric_message(17), numeric_message(16), numeric_message(15)],
        vec![numeric_message(14), numeric_message(13), numeric_message(12)],
        vec![existing],
        vec![numeric_message(9), numeric_message(8), numeric_message(7)],
        vec![],
    ], false);
    let history = History::new(&fixture.core, api.clone(), cfg(3));
    let ck = chat();
    let latest = history.refresh(&ck, 3).await.unwrap();
    assert_eq!(latest.message_ids(), ["20", "21", "22"]);
    assert_eq!(latest.timestamp_history, Some(TimestampHistory::Partial));
    let (conv, gaps) = {
        let ingest = fixture.lock().unwrap();
        let db = ingest.db().conn();
        let conv = ch_db::conversation_rowid(db, "acc", "c1").unwrap().unwrap();
        let gaps = ch_db::list_history_gaps(db, conv, "").unwrap();
        assert_eq!(gaps.len(), 1);
        (conv, gaps)
    };

    // Load into the gap instead of moving the user directly to the old island.
    let page = history.older(&ck, Some("20"), 3).await.unwrap();
    assert_eq!(page.message_ids(), ["19", "18"]);
    assert!(page.more_older);
    for (before, ids) in [("19", ["15", "16", "17"]), ("15", ["12", "13", "14"])] {
        let page = history.older(&ck, Some(before), 3).await.unwrap();
        assert_eq!(page.message_ids(), ids);
        assert!(page.more_older);
    }
    let page = history.older(&ck, Some("12"), 3).await.unwrap();
    assert_eq!(page.message_ids(), ["11"]);
    assert_eq!(page.messages().next().unwrap().text.as_deref(), Some("message 11"));
    let page = history.older(&ck, Some("11"), 3).await.unwrap();
    assert_eq!(page.message_ids(), ["8", "9", "10"]);
    assert!(page.more_older);
    let page = history.older(&ck, Some("7"), 3).await.unwrap();
    assert!(page.items.is_empty() && !page.more_older);
    assert_eq!(page.timestamp_history, Some(TimestampHistory::NoProgress));
    assert_eq!(api.cutoffs(), [at(20), at(19), at(15), at(12), at(10), at(7)]);

    let result = history.fill_gap(&ck, gaps[0].id).await.unwrap();
    assert!(!result.closed && result.pages == 0);
    {
        let ingest = fixture.lock().unwrap();
        let db = ingest.db().conn();
        assert_eq!(ch_db::list_history_gaps(db, conv, "").unwrap(), gaps);
        let state = ch_db::get_history_state(db, conv, "").unwrap().unwrap();
        assert_eq!(state.older_cursor.as_deref(), Some("max-recent-v1:fixture"));
        assert!(!state.reached_start);
    }
    fixture.core.shutdown().await;
}

#[tokio::test]
async fn max_older_empty_gap_sample_reveals_saved_island_without_closing_gap() {
    use super::TimestampHistory;
    let fixture = shared_ingest_for("max").await;
    seed_max(&fixture);
    let api = TimestampPlatform::new(vec![vec![], vec![]], false);
    let history = History::new(&fixture.core, api.clone(), cfg(3));
    let ck = chat();
    assert_eq!(history.refresh(&ck, 5).await.unwrap().message_ids(), ["20", "21", "22"]);
    let saved = history.older(&ck, Some("20"), 3).await.unwrap();
    assert_eq!(saved.message_ids(), ["10", "11"]);
    assert_eq!(saved.timestamp_history, Some(TimestampHistory::NoProgress));
    assert!(saved.more_older);
    let oldest = history.older(&ck, Some("10"), 3).await.unwrap();
    assert!(oldest.items.is_empty() && !oldest.more_older);
    assert_eq!(api.cutoffs(), [at(20), at(10)]);
    {
        let ingest = fixture.lock().unwrap();
        let db = ingest.db().conn();
        let conv = ch_db::conversation_rowid(db, "acc", "c1").unwrap().unwrap();
        assert_eq!(ch_db::list_history_gaps(db, conv, "").unwrap().len(), 1);
        assert!(!ch_db::get_history_state(db, conv, "").unwrap().unwrap().reached_start);
    }
    fixture.core.shutdown().await;
}

#[tokio::test]
async fn max_older_rejects_an_equal_cutoff_or_duplicate_in_the_entire_sample() {
    let fixture = shared_ingest_for("max").await;
    seed_max(&fixture);
    let api = TimestampPlatform::new(vec![
        vec![numeric_message(10), numeric_message(9)],
        vec![numeric_message(9), numeric_message(9)],
    ], false);
    let history = History::new(&fixture.core, api, cfg(3));
    for _ in 0..2 {
        assert!(history.older(&chat(), Some("10"), 3).await.is_err());
        assert_eq!(history.open(&chat(), 10).await.unwrap().message_ids(), ["10", "11"]);
    }
    fixture.core.shutdown().await;
}

#[tokio::test]
async fn max_older_discards_a_sample_after_clear_or_connected_interval_revocation() {
    for clear in [true, false] {
        let fixture = shared_ingest_for("max").await;
        seed_max(&fixture);
        let api = TimestampPlatform::new(vec![vec![numeric_message(9)]], true);
        let history = History::new(&fixture.core, api.clone(), cfg(3));
        let caller = {
            let history = history.clone();
            tokio::spawn(async move { history.older(&chat(), Some("10"), 3).await })
        };
        tokio::time::timeout(Duration::from_secs(3), api.entered.notified()).await.unwrap();
        if clear {
            // Deliberately clear below the in-flight response so its rejection
            // requires the generation fence, not the clear's row suppression.
            synthetic_clear(&fixture, 8);
        } else {
            api.connected.cancel();
        }
        api.release.notify_one();
        assert!(tokio::time::timeout(Duration::from_secs(3), caller).await.unwrap().unwrap().is_err());
        assert_eq!(history.open(&chat(), 10).await.unwrap().message_ids(), ["10", "11"]);
        fixture.core.shutdown().await;
    }
}

fn live(ing: &SharedIngest, range: std::ops::Range<usize>) {
    let msgs: Vec<Message> = range.map(|i| message("c1", i)).collect();
    let ev = Event::from_params(
        "messages.upsert",
        json!({"account_id": "acc", "messages": msgs}),
    )
    .unwrap()
    .unwrap();
    ing.lock().unwrap().apply("fake", ev).unwrap();
}

fn cfg(page: u32) -> HistoryConfig {
    HistoryConfig {
        page_size: page,
        max_fetch_pages: 20,
        on_demand_fill_pages: 20,
        ..Default::default()
    }
}

fn ids(range: std::ops::Range<usize>) -> Vec<String> {
    range.map(mid).collect()
}

fn page_ids(p: &crate::history::Page) -> Vec<String> {
    p.message_ids().into_iter().map(str::to_owned).collect()
}

fn gap_count(ing: &SharedIngest) -> i64 {
    ing.lock()
        .unwrap()
        .db()
        .conn()
        .query_row("SELECT COUNT(*) FROM history_gap", [], |r| r.get(0))
        .unwrap()
}

fn chat() -> ChatKey {
    ChatKey::new("acc", "c1")
}

#[tokio::test]
async fn open_serves_the_database_first_then_refresh_fetches() {
    let ing = shared_ingest().await;
    live(&ing, 97..100);
    let p = Platform::new(100, &[]);
    let h = History::new(&ing.core, p.clone(), cfg(50));

    let page = h.open(&chat(), 20).await.unwrap();
    assert_eq!(page_ids(&page), ids(97..100));
    assert!(page.more_older, "start not reached yet");
    assert!(
        p.calls("messages.fetch_recent").is_empty(),
        "open never calls the plugin"
    );

    let page = h.refresh(&chat(), 20).await.unwrap();
    assert_eq!(page_ids(&page), ids(80..100));
    assert!(page.more_older && !page.more_newer);
    assert_eq!(p.calls("messages.fetch_recent").len(), 1);
    assert!(p.calls("messages.fetch_recent")[0].get("cursor").is_none());
    assert_eq!(
        gap_count(&ing),
        0,
        "the fresh page contains the stored newest"
    );
}

#[tokio::test]
async fn page_older_until_the_start() {
    let ing = shared_ingest().await;
    let p = Platform::new(120, &[]);
    let h = History::new(&ing.core, p.clone(), cfg(50));
    let mut page = h.refresh(&chat(), 30).await.unwrap();
    let mut all = page_ids(&page);
    let mut rounds = 0;
    while page.more_older {
        let oldest = all[0].clone();
        page = h.older(&chat(), Some(&oldest), 30).await.unwrap();
        assert!(page.more_newer);
        let mut got = page_ids(&page);
        got.extend(all);
        all = got;
        rounds += 1;
        assert!(rounds < 10);
    }
    assert_eq!(
        all,
        ids(0..120),
        "contiguous, no duplicates, down to the first message"
    );
    // 1 newest page + 2 older pages (50, 50, 20); the last one has no next_cursor.
    let calls = p.calls("messages.fetch_recent");
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[1]["cursor"], "70");
    assert_eq!(calls[2]["cursor"], "20");
    // Once the start is reached, nothing more is fetched.
    let again = h.older(&chat(), Some("m0000"), 30).await.unwrap();
    assert!(again.items.is_empty() && !again.more_older);
    assert_eq!(p.calls("messages.fetch_recent").len(), 3);
}

#[tokio::test]
async fn gap_after_offline_is_detected_and_filled_with_a_multi_page_cursor() {
    let ing = shared_ingest().await;
    let p = Platform::new(200, &["history.fill_gap"]);
    *p.visible.lock().unwrap() = 60;
    let h = History::new(&ing.core, p.clone(), cfg(20));
    h.refresh(&chat(), 20).await.unwrap();
    // Offline while 140 messages arrive.
    *p.visible.lock().unwrap() = 200;
    let page = h.refresh(&chat(), 100).await.unwrap();
    assert_eq!(gap_count(&ing), 1);
    let gap = page
        .gaps()
        .next()
        .expect("the newest page ends at a gap marker")
        .clone();
    assert!(
        matches!(page.items[0], Item::Gap(_)),
        "marker at the old end"
    );
    assert_eq!(gap.after_message_id, "m0059");
    assert_eq!(gap.before_message_id.as_deref(), Some("m0180"));
    assert_eq!(page_ids(&page), ids(180..200));
    assert!(page.more_older);

    // The stored messages below the gap are hidden from the newest window, but the window
    // below it is reachable once the gap closes. Fill on demand: 120 hidden at 20 per page.
    let fill = h.fill_gap(&chat(), gap.gap_id).await.unwrap();
    assert!(fill.closed);
    assert_eq!(fill.pages, 6);
    let calls = p.calls("history.fill_gap");
    assert_eq!(calls.len(), 6);
    assert!(calls[0].get("cursor").is_none());
    assert_eq!(calls[0]["after_message_id"], "m0059");
    assert_eq!(calls[0]["before_message_id"], "m0180");
    assert_eq!(calls[1]["cursor"], "80");
    assert_eq!(
        calls[1]["after_message_id"], "m0079",
        "the lower edge advances"
    );
    assert_eq!(calls[5]["cursor"], "160");
    assert_eq!(gap_count(&ing), 0);

    let page = h.open(&chat(), 200).await.unwrap();
    assert_eq!(page_ids(&page), ids(40..200), "contiguous after the fill");
    assert_eq!(page.gaps().count(), 0);
}

#[tokio::test]
async fn scrolling_into_a_gap_fills_it_top_down_without_fill_gap() {
    let ing = shared_ingest().await;
    let p = Platform::new(150, &[]);
    *p.visible.lock().unwrap() = 30;
    let h = History::new(&ing.core, p.clone(), cfg(20));
    h.refresh(&chat(), 20).await.unwrap();
    *p.visible.lock().unwrap() = 150;
    let page = h.refresh(&chat(), 20).await.unwrap();
    assert_eq!(page_ids(&page), ids(130..150));
    assert_eq!(gap_count(&ing), 1);

    // Scroll up past the fresh page: the gap is filled via fetch_recent paging (cursor tagged
    // `recent:`), never history.fill_gap.
    let mut all = page_ids(&page);
    let mut page = page;
    while page.more_older {
        page = h.older(&chat(), Some(&all[0].clone()), 25).await.unwrap();
        assert_eq!(page.gaps().count(), 0, "filled on demand");
        let mut got = page_ids(&page);
        got.extend(all);
        all = got;
    }
    assert_eq!(all, ids(0..150));
    assert!(p.calls("history.fill_gap").is_empty());
    assert_eq!(gap_count(&ing), 0);
    let cursors: Vec<Value> = p
        .calls("messages.fetch_recent")
        .iter()
        .map(|c| c.get("cursor").cloned().unwrap_or(Value::Null))
        .collect();
    // refresh, refresh, then the gap from "130" down to the stored edge (m0029),
    // then the older chain ("10" from the first refresh).
    assert_eq!(
        cursors[..4],
        [Value::Null, Value::Null, json!("130"), json!("110")]
    );
    assert!(cursors.contains(&json!("10")));
}

#[tokio::test]
async fn scrolling_newer_at_an_exact_gap_edge_respects_the_fill_budget() {
    let ing = shared_ingest().await;
    let p = Platform::new(30, &[]);
    let h = History::new(
        &ing.core,
        p.clone(),
        HistoryConfig {
            on_demand_fill_pages: 1,
            ..cfg(20)
        },
    );
    h.refresh(&chat(), 20).await.unwrap(); // m0010..m0029
    *p.visible.lock().unwrap() = 70;
    h.refresh(&chat(), 20).await.unwrap(); // m0050..m0069

    let page = h.newer(&chat(), "m0010", 18).await.unwrap();
    assert_eq!(page_ids(&page), ids(11..29));
    assert_eq!(page.gaps().count(), 0);
    assert_eq!(p.calls("messages.fetch_recent").len(), 2);

    // Exactly 19 stored messages reach the marker. One top-down fetch per call
    // moves the upper edge to m0030, then overlaps the stored lower edge m0029.
    let page = h.newer(&chat(), "m0010", 19).await.unwrap();
    assert_eq!(page_ids(&page), ids(11..30));
    let gap = page.gaps().next().unwrap();
    assert_eq!(gap.before_message_id.as_deref(), Some("m0030"));
    assert_eq!(p.calls("messages.fetch_recent").len(), 3);

    let page = h.newer(&chat(), "m0010", 19).await.unwrap();
    assert_eq!(page_ids(&page), ids(11..30));
    assert_eq!(page.gaps().count(), 0);
    assert_eq!(gap_count(&ing), 0);
    assert_eq!(p.calls("messages.fetch_recent").len(), 4);
}

#[tokio::test]
async fn jump_to_date_with_history_around_records_the_hole_above_the_island() {
    let ing = shared_ingest().await;
    let p = Platform::new(300, &["history.jump_to_date", "history.fill_gap"]);
    let h = History::new(&ing.core, p.clone(), cfg(20));
    h.refresh(&chat(), 20).await.unwrap(); // m0280..m0299 stored

    let page = h.jump_to_date(&chat(), at(100), 10).await.unwrap();
    assert_eq!(page.target.as_deref(), Some("m0100"));
    assert_eq!(page_ids(&page), ids(95..105));
    assert_eq!(p.calls("history.around").len(), 1);
    assert_eq!(
        gap_count(&ing),
        1,
        "between the island and the stored history"
    );

    // Scrolling down from the island fills the hole bottom-up from the around page's
    // newer_cursor.
    let page = h.newer(&chat(), "m0109", 200).await.unwrap();
    assert_eq!(page_ids(&page), ids(110..300));
    assert!(!page.more_newer);
    let fills = p.calls("history.fill_gap");
    assert_eq!(fills[0]["cursor"], "110");
    assert_eq!(gap_count(&ing), 0);

    // Older than the island continues from the around page's older_cursor.
    let page = h.older(&chat(), Some("m0090"), 5).await.unwrap();
    assert_eq!(page_ids(&page), ids(85..90));
    assert_eq!(
        p.calls("messages.fetch_recent").last().unwrap()["cursor"],
        "90"
    );

    // A date the stored history covers is served without the plugin.
    let n = p.calls.lock().unwrap().len();
    let page = h.jump_to_date(&chat(), at(200) + 1, 4).await.unwrap();
    assert_eq!(page_ids(&page), ids(199..203));
    assert_eq!(page.target.as_deref(), Some("m0201"));
    assert_eq!(p.calls.lock().unwrap().len(), n);
}

#[tokio::test]
async fn jump_to_date_without_capability_pages_older() {
    let ing = shared_ingest().await;
    let p = Platform::new(100, &[]);
    let h = History::new(&ing.core, p.clone(), cfg(20));
    let page = h.jump_to_date(&chat(), at(30), 6).await.unwrap();
    assert_eq!(page.target.as_deref(), Some("m0030"));
    assert_eq!(page_ids(&page), ids(27..33));
    assert!(p.calls("history.around").is_empty());
    // newest page, then cursors 80, 60, 40.
    assert_eq!(p.calls("messages.fetch_recent").len(), 4);
}

#[tokio::test(start_paused = true)]
async fn concurrent_identical_requests_share_one_call() {
    let ing = shared_ingest().await;
    let p = Platform::new(100, &[]);
    *p.delay.lock().unwrap() = Duration::from_secs(1);
    let h = History::new(&ing.core, p.clone(), cfg(20));
    let ck = chat();
    let (a, b, c) = tokio::join!(h.refresh(&ck, 20), h.refresh(&ck, 20), h.refresh(&ck, 20));
    assert_eq!(a.unwrap(), b.unwrap());
    assert!(c.is_ok());
    assert_eq!(p.calls("messages.fetch_recent").len(), 1);

    let (a, b) = tokio::join!(
        h.older(&ck, Some("m0080"), 15),
        h.older(&ck, Some("m0080"), 15)
    );
    assert_eq!(page_ids(&a.unwrap()), ids(65..80));
    assert_eq!(page_ids(&b.unwrap()), ids(65..80));
    assert_eq!(p.calls("messages.fetch_recent").len(), 2);

    // A later identical request is not served from a stale result.
    h.refresh(&chat(), 20).await.unwrap();
    assert_eq!(p.calls("messages.fetch_recent").len(), 3);
}

#[tokio::test(start_paused = true)]
async fn flood_wait_backs_off_for_the_given_seconds() {
    let ing = shared_ingest().await;
    let p = Platform::new(100, &[]);
    let h = History::new(&ing.core, p.clone(), cfg(20));

    p.flood_next("messages.fetch_recent", 30);
    let err = h.refresh(&chat(), 20).await.unwrap_err();
    let HistoryError::FloodWait {
        method,
        retry_after,
    } = err
    else {
        panic!("{err:?}")
    };
    assert_eq!(method, "messages.fetch_recent");
    assert!(retry_after > Duration::from_secs(29) && retry_after <= Duration::from_secs(30));
    assert_eq!(p.calls("messages.fetch_recent").len(), 1);

    // Nothing is sent before it elapses.
    tokio::time::advance(Duration::from_secs(10)).await;
    assert!(matches!(
        h.refresh(&chat(), 20).await,
        Err(HistoryError::FloodWait { .. })
    ));
    assert_eq!(p.calls("messages.fetch_recent").len(), 1);
    let left = h
        .flood_wait_remaining("acc", "messages.fetch_recent")
        .unwrap();
    assert!(left <= Duration::from_secs(20));

    tokio::time::advance(Duration::from_secs(21)).await;
    h.refresh(&chat(), 20).await.unwrap();
    assert_eq!(p.calls("messages.fetch_recent").len(), 2);

    // A short wait is absorbed inline.
    p.flood_next("messages.fetch_recent", 3);
    let t0 = Instant::now();
    h.older(&chat(), Some("m0080"), 30).await.unwrap();
    assert!(t0.elapsed() >= Duration::from_secs(3));
    let times = p.call_times("messages.fetch_recent");
    assert_eq!(times.len(), 5);
    assert!(times[3] - times[2] >= Duration::from_secs(3));
}

#[tokio::test(start_paused = true)]
async fn background_filler_is_rate_limited_and_waits_out_flood() {
    let ing = shared_ingest().await;
    let p = Platform::new(200, &["history.fill_gap"]);
    *p.visible.lock().unwrap() = 50;
    let config = HistoryConfig {
        background_interval: Duration::from_secs(2),
        ..cfg(20)
    };
    let h = History::new(&ing.core, p.clone(), config);
    h.refresh(&chat(), 20).await.unwrap();
    *p.visible.lock().unwrap() = 200;
    h.refresh(&chat(), 20).await.unwrap();
    assert_eq!(gap_count(&ing), 1); // m0050..m0179 hidden: 130 = 7 pages of 20

    p.flood_next("history.fill_gap", 15);
    let cancel = CancellationToken::new();
    let task = h.spawn_background(cancel.clone());
    // Await actual steps, not a far-future timer: paused Tokio time may advance
    // that timer while the new blocking DB worker is still settling.
    for _ in 0..16 {
        h.0.background_settled.notified().await;
        if gap_count(&ing) == 0 { break; }
    }
    assert_eq!(gap_count(&ing), 0, "background closed the gap");
    let times = p.call_times("history.fill_gap");
    assert_eq!(times.len(), 8, "one flooded attempt + 7 pages");
    assert!(
        times[1] - times[0] >= Duration::from_secs(15),
        "waited out FLOOD_WAIT"
    );
    for w in times[1..].windows(2) {
        assert!(w[1] - w[0] >= Duration::from_secs(2), "rate limit");
    }
    let page = h.open(&chat(), 300).await.unwrap();
    assert_eq!(page_ids(&page), ids(30..200));
    cancel.cancel();
    task.await.unwrap();
}

#[tokio::test]
async fn unknown_account_and_message_are_errors() {
    let ing = shared_ingest().await;
    let p = Platform::new(10, &[]);
    let h = History::new(&ing.core, p, cfg(20));
    assert!(matches!(
        h.refresh(&ChatKey::new("nope", "c1"), 10).await,
        Err(HistoryError::UnknownAccount(_))
    ));
    assert!(matches!(
        h.older(&chat(), Some("m9999"), 10).await,
        Err(HistoryError::UnknownMessage(_))
    ));
}

#[tokio::test]
async fn a_gap_cannot_be_filled_through_another_chat_or_topic() {
    let ingest = shared_ingest().await;
    live(&ingest, 0..4);
    let gap_id = {
        let guard = ingest.lock().unwrap();
        let conn = guard.db().conn();
        let conversation_id = ch_db::conversation_rowid(conn, "acc", "c1")
            .unwrap()
            .unwrap();
        ch_db::insert_history_gap(
            conn,
            &ch_db::HistoryGapRow {
                conversation_id,
                after_message_id: mid(0),
                before_message_id: Some(mid(3)),
                ..Default::default()
            },
        )
        .unwrap()
    };
    let platform = Platform::new(4, &["history.fill_gap"]);
    let history = History::new(&ingest.core, platform.clone(), cfg(2));
    for wrong in [
        ChatKey::new("acc", "other"),
        chat().with_topic("other-topic"),
    ] {
        assert!(history.fill_gap(&wrong, gap_id).await.is_err());
    }
    assert!(platform.calls("history.fill_gap").is_empty());
    assert_eq!(gap_count(&ingest), 1);
}

#[tokio::test]
async fn service_changes_are_published_after_message_commit() {
    let ingest = shared_ingest().await;
    let platform = Platform::new(3, &[]);
    let bus = crate::runtime::ChangeBus::default();
    let mut changes = bus.subscribe();
    let history = History::with_bus(&ingest.core, platform, cfg(3), bus);
    history.refresh(&chat(), 3).await.unwrap();
    let change = changes.try_recv().unwrap();
    assert!(matches!(
        change,
        crate::runtime::CoreChange::Local {
            service: "history",
            ..
        }
    ));
    assert_eq!(page_ids(&history.open(&chat(), 0).await.unwrap()), ids(0..3));
    assert_eq!(
        history.open(&chat(), u32::MAX).await.unwrap().messages().count(),
        3
    );
}

#[tokio::test]
async fn scrolling_returns_an_exactly_full_stored_window_without_plugin_io() {
    let ingest = shared_ingest().await;
    live(&ingest, 0..3);
    let platform = Platform::new(100, &[]);
    let history = History::new(&ingest.core, platform.clone(), cfg(20));
    assert_eq!(
        page_ids(&history.older(&chat(), None, 3).await.unwrap()),
        ids(0..3)
    );
    assert!(platform.calls("messages.fetch_recent").is_empty());
}

struct FixedPage(Value);

#[async_trait]
impl PluginApi for FixedPage {
    fn capabilities(&self, _: &str) -> Option<Arc<Capabilities>> {
        Some(Arc::new(Capabilities::new()))
    }
    async fn call(&self, _: &str, method: &str, _: Value) -> Result<Value, HostError> {
        assert_eq!(method, "messages.fetch_recent");
        Ok(self.0.clone())
    }
}

#[tokio::test]
async fn history_pages_validate_every_effective_message_before_writing() {
    let ingest = shared_ingest().await;
    let guard = ingest.lock().unwrap();
    let ing = &*guard;
    let conn = ing.db().conn();
    let valid = message("c1", 10);
    let foreign = message("another-chat", 11);
    assert!(
        ing.apply_history_page(
            "fake",
            "acc",
            "c1",
            Some("topic-a"),
            &[valid.clone(), foreign],
            Some(Some("next"))
        )
        .is_err()
    );
    assert!(
        ch_db::conversation_rowid(conn, "acc", "c1")
            .unwrap()
            .is_none()
    );
    assert!(
        ch_db::conversation_rowid(conn, "acc", "another-chat")
            .unwrap()
            .is_none()
    );

    // Whole-chat pages can carry messages from all topics.
    let mut sibling = message("c1", 20);
    sibling.topic_id = Some("topic-b".into());
    ing.apply_history_page("fake", "acc", "c1", None, &[sibling.clone()], None)
        .unwrap();
    let conv = ch_db::conversation_rowid(conn, "acc", "c1")
        .unwrap()
        .unwrap();
    sibling.topic_id = None; // absence must retain the known sibling topic
    assert!(
        ing.apply_history_page(
            "fake",
            "acc",
            "c1",
            Some("topic-a"),
            &[valid.clone(), sibling],
            Some(Some("bad-cursor"))
        )
        .is_err()
    );
    assert!(ch_db::get_message(conn, conv, &valid.id).unwrap().is_none());
    assert!(
        ch_db::get_history_state(conn, conv, "topic-a")
            .unwrap()
            .is_none()
    );

    let mut explicit_foreign = message("c1", 21);
    explicit_foreign.topic_id = Some("topic-b".into());
    assert!(
        ing.apply_history_page(
            "fake",
            "acc",
            "c1",
            Some("topic-a"),
            &[valid.clone(), explicit_foreign],
            None
        )
        .is_err()
    );

    // New/unknown messages inherit topic context. Later omissions keep their merged fields.
    ing.apply_history_page(
        "fake",
        "acc",
        "c1",
        Some("topic-a"),
        std::slice::from_ref(&valid),
        None,
    )
        .unwrap();
    let mut partial = valid.clone();
    partial.text = None;
    ing.apply_history_page("fake", "acc", "c1", Some("topic-a"), &[partial], None)
        .unwrap();
    let row = ch_db::get_message(conn, conv, &valid.id).unwrap().unwrap();
    assert_eq!(row.topic_id.as_deref(), Some("topic-a"));
    assert_eq!(row.text.as_deref(), Some("message 10"));
}

#[tokio::test]
async fn sibling_topic_anchors_and_foreign_corrupt_gaps_are_rejected_without_mutation() {
    let ingest = shared_ingest().await;
    let gap = {
        let ing = ingest.lock().unwrap();
        let mut m = message("c1", 0);
        m.topic_id = Some("topic-b".into());
        ing.apply_history_page("fake", "acc", "c1", None, &[m], None)
            .unwrap();
        let conn = ing.db().conn();
        let conv = ch_db::conversation_rowid(conn, "acc", "c1")
            .unwrap()
            .unwrap();
        ch_db::insert_history_gap(
            conn,
            &ch_db::HistoryGapRow {
                conversation_id: conv,
                topic_id: "topic-b".into(),
                after_message_id: "not-stored".into(),
                ..Default::default()
            },
        )
        .unwrap()
    };
    let platform = Platform::new(50, &["history.fill_gap"]);
    let history = History::new(&ingest.core, platform.clone(), cfg(10));
    let topic_a = chat().with_topic("topic-a");
    assert!(matches!(
        history.older(&topic_a, Some(&mid(0)), 10).await,
        Err(HistoryError::UnknownMessage(_))
    ));
    assert!(matches!(
        history.newer(&topic_a, &mid(0), 10).await,
        Err(HistoryError::UnknownMessage(_))
    ));
    assert!(history.fill_gap(&topic_a, gap).await.is_err());
    let remaining: i64 = ingest
        .lock()
        .unwrap()
        .db()
        .conn()
        .query_row("SELECT count(*) FROM history_gap WHERE id=?1", [gap], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(
        remaining, 1,
        "foreign broken gaps must not be repaired/deleted by lookup"
    );
    assert!(platform.calls("history.fill_gap").is_empty());
    assert!(platform.calls("messages.fetch_recent").is_empty());
}

#[tokio::test]
async fn refresh_detects_missing_history_when_new_head_has_the_same_timestamp() {
    let ingest = shared_ingest().await;
    live(&ingest, 0..1);
    let mut first = message("c1", 2);
    let mut second = message("c1", 1);
    first.sent_at = Timestamp::from_unix_millis(BASE).unwrap();
    second.sent_at = first.sent_at;
    let api = Arc::new(FixedPage(
        json!({"messages":[first,second],"next_cursor":"older"}),
    ));
    let history = History::new(&ingest.core, api, cfg(10));
    let page = history.refresh(&chat(), 10).await.unwrap();
    let gap = page.gaps().next().unwrap();
    assert_eq!(gap.after_message_id, mid(0));
    assert_eq!(
        gap.before_message_id,
        Some(mid(2)),
        "persisted (timestamp,rowid) order is authoritative"
    );
    assert_eq!(gap_count(&ingest), 1);
}

#[tokio::test]
async fn failed_gap_insertion_rolls_back_messages_cursor_and_notifications() {
    let ingest = shared_ingest().await;
    live(&ingest, 0..1);
    ingest
        .lock()
        .unwrap()
        .db()
        .conn()
        .execute_batch(
            "CREATE TEMP TRIGGER reject_gap BEFORE INSERT ON history_gap
         BEGIN SELECT RAISE(ABORT,'injected gap failure'); END;",
        )
        .unwrap();
    let bus = crate::runtime::ChangeBus::default();
    let mut changes = bus.subscribe();
    let history = History::with_bus(&ingest.core, Platform::new(100, &[]), cfg(10), bus);
    assert!(history.refresh(&chat(), 10).await.is_err());
    {
        let ing = ingest.lock().unwrap();
        let conn = ing.db().conn();
        let conv = ch_db::conversation_rowid(conn, "acc", "c1")
            .unwrap()
            .unwrap();
        assert!(ch_db::get_message(conn, conv, &mid(99)).unwrap().is_none());
        assert!(ch_db::get_history_state(conn, conv, "").unwrap().is_none());
        assert_eq!(
            ch_db::get_conversation(conn, "acc", "c1")
                .unwrap()
                .unwrap()
                .last_message_at,
            Some(at(0))
        );
        conn.execute_batch("DROP TRIGGER reject_gap;").unwrap();
    }
    assert!(changes.try_recv().is_err());
    assert_eq!(gap_count(&ingest), 0);
    history.refresh(&chat(), 10).await.unwrap();
    assert_eq!(
        gap_count(&ingest),
        1,
        "a retry must still detect the original hole"
    );
}

#[tokio::test]
async fn failed_gap_close_rolls_back_the_fetched_fill_page() {
    let ingest = shared_ingest().await;
    live(&ingest, 0..1);
    let history = History::new(
        &ingest.core,
        Platform::new(20, &["history.fill_gap"]),
        cfg(10),
    );
    let page = history.refresh(&chat(), 10).await.unwrap();
    let gap = page.gaps().next().unwrap().gap_id;
    ingest
        .lock()
        .unwrap()
        .db()
        .conn()
        .execute_batch(
            "CREATE TEMP TRIGGER reject_close BEFORE DELETE ON history_gap
         BEGIN SELECT RAISE(ABORT,'injected close failure'); END;",
        )
        .unwrap();
    assert!(history.fill_gap(&chat(), gap).await.is_err());
    {
        let ing = ingest.lock().unwrap();
        let conn = ing.db().conn();
        let conv = ch_db::conversation_rowid(conn, "acc", "c1")
            .unwrap()
            .unwrap();
        assert!(ch_db::get_message(conn, conv, &mid(1)).unwrap().is_none());
        assert_eq!(
            ch_db::list_history_gaps(conn, conv, "").unwrap()[0].after_message_id,
            mid(0)
        );
        conn.execute_batch("DROP TRIGGER reject_close;").unwrap();
    }
    assert!(history.fill_gap(&chat(), gap).await.unwrap().closed);
}

#[tokio::test]
async fn failed_island_split_rolls_back_new_messages_and_preserves_the_old_gap() {
    let ingest = shared_ingest().await;
    live(&ingest, 0..10);
    let history = History::new(
        &ingest.core,
        Platform::new(200, &["history.fill_gap", "history.jump_to_date"]),
        cfg(20),
    );
    history.refresh(&chat(), 20).await.unwrap();
    let before = {
        let ing = ingest.lock().unwrap();
        let conn = ing.db().conn();
        let conv = ch_db::conversation_rowid(conn, "acc", "c1")
            .unwrap()
            .unwrap();
        conn.execute_batch(
            "CREATE TEMP TRIGGER reject_split BEFORE INSERT ON history_gap
            BEGIN SELECT RAISE(ABORT,'injected split failure'); END;",
        )
        .unwrap();
        ch_db::list_history_gaps(conn, conv, "").unwrap()
    };
    assert!(history.jump_to_date(&chat(), at(100), 20).await.is_err());
    let ing = ingest.lock().unwrap();
    let conn = ing.db().conn();
    let conv = ch_db::conversation_rowid(conn, "acc", "c1")
        .unwrap()
        .unwrap();
    assert_eq!(ch_db::list_history_gaps(conn, conv, "").unwrap(), before);
    assert!(ch_db::get_message(conn, conv, &mid(100)).unwrap().is_none());
}

#[tokio::test]
async fn first_date_jump_keeps_newer_history_reachable_with_or_without_fill_capability() {
    for fill in [false, true] {
        let ingest = shared_ingest().await;
        let caps = if fill {
            vec!["history.jump_to_date", "history.fill_gap"]
        } else {
            vec!["history.jump_to_date"]
        };
        let platform = Platform::new(100, &caps);
        let history = History::new(&ingest.core, platform.clone(), cfg(20));
        let page = history.jump_to_date(&chat(), at(40), 20).await.unwrap();
        assert_eq!(page.target, Some(mid(40)));
        assert_eq!(gap_count(&ingest), 1);
        let next = history.newer(&chat(), &mid(49), 50).await.unwrap();
        assert_eq!(page_ids(&next), ids(50..100));
        assert_eq!(gap_count(&ingest), 0);
        if fill {
            assert_eq!(platform.calls("history.fill_gap")[0]["cursor"], "50");
        }
    }
}

/// The first network response remains pending until explicitly released. No storage
/// lease may follow the request into this wait.
struct StalledPage {
    calls: std::sync::atomic::AtomicUsize,
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
}
#[async_trait]
impl PluginApi for StalledPage {
    fn capabilities(&self, _: &str) -> Option<Arc<Capabilities>> {
        Some(Arc::new(Capabilities::new()))
    }
    async fn call(&self, _: &str, _: &str, _: Value) -> Result<Value, HostError> {
        if self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            self.entered.notify_one();
            self.release.notified().await;
        }
        Ok(json!({"messages":[message("c1", 3)]}))
    }
}

#[tokio::test]
async fn revoked_network_generation_cannot_join_or_write_into_equal_timestamp_replacement() {
    let fixture = shared_ingest().await;
    fixture.lock().unwrap().db().conn().execute("UPDATE account SET created_at=1", []).unwrap();
    let api = Arc::new(StalledPage {
        calls:Default::default(), entered:Default::default(), release:Default::default(),
    });
    let history = History::new(&fixture.core, api.clone(), cfg(10));
    let cached = history.open(&chat(), 10).await.unwrap();
    let old_owner = cached.owner_observation().unwrap().clone();
    history.0.flood.lock().unwrap().insert((old_owner.clone(), "old.method".into()), Instant::now()+Duration::from_secs(600));
    history.0.gap_errors.lock().unwrap().insert((old_owner.clone(), None, 7), (1, Instant::now()+Duration::from_secs(600)));
    let old_request = {
        let history=history.clone();
        tokio::spawn(async move { history.refresh(&chat(), 10).await })
    };
    api.entered.notified().await;
    // An outstanding platform call owns no storage guard and cannot block removal.
    tokio::time::timeout(Duration::from_secs(2), fixture.core.accounts().remove("acc")).await.unwrap().unwrap();
    fixture.core.accounts().add(NewAccount::new("fake").id("acc").no_start()).await.unwrap();
    fixture.lock().unwrap().db().conn().execute("UPDATE account SET created_at=1", []).unwrap();
    api.release.notify_one();
    assert!(matches!(old_request.await.unwrap(), Err(HistoryError::UnknownAccount(_))));
    let fresh = history.refresh(&chat(), 10).await.unwrap();
    assert_eq!(page_ids(&fresh), ids(3..4));
    assert_ne!(fresh.owner_observation(), Some(&old_owner));
    assert_eq!(api.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert!(history.0.inflight.lock().unwrap().is_empty());
    assert!(history.0.flood.lock().unwrap().is_empty());
    assert!(history.0.gap_errors.lock().unwrap().is_empty());
    assert!(history.projection_lease(&old_owner).await.is_err());
    history.close(); history.drain().await; fixture.core.shutdown().await;
}

#[tokio::test(flavor="multi_thread", worker_threads=2)]
async fn detached_actual_writer_retains_guard_and_drain_until_final_revoke_rolls_back() {
    let fixture = shared_ingest().await;
    let history = History::new(&fixture.core, Platform::new(0, &[]), cfg(10));
    let ctx = history.ctx(&chat()).await.unwrap();
    let old = ctx.owner.clone();
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
    let caller = {
        let history=history.clone();
        tokio::spawn(async move {
            let ctx=history.serial(&ctx, &chat()).await?;
            history.work(&ctx, move |_, ingest, owner, stop| {
                ingest.apply_history_page_owned("fake", "acc", "c1", None,
                    &[message("c1", 1)], Some(Some("pending-cursor")), owner, stop, None,
                    move |conn, conv, now| {
                        ch_db::insert_history_gap(conn, &ch_db::types::HistoryGapRow {
                            conversation_id:conv, after_message_id:mid(1), created_at:now,
                            ..Default::default()
                        })?;
                        let _=entered_tx.send(());
                        release_rx.recv().unwrap();
                        Ok(())
                    })?;
                Ok::<_,HistoryError>(())
            }).await
        })
    };
    entered_rx.await.unwrap();
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    let removal = {
        let accounts=fixture.core.accounts().clone();
        tokio::spawn(async move { accounts.remove("acc").await })
    };
    old.revocation().cancelled().await;
    assert!(!removal.is_finished(), "actual blocking writer still owns the storage guard");
    history.close();
    let draining = { let history=history.clone(); tokio::spawn(async move { history.drain().await }) };
    tokio::task::yield_now().await;
    assert!(!draining.is_finished(), "caller cancellation does not settle the actual writer");
    release_tx.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), draining).await.unwrap().unwrap();
    tokio::time::timeout(Duration::from_secs(2), removal).await.unwrap().unwrap().unwrap();
    {
    let ingest=fixture.lock().unwrap();
    for table in ["message", "conversation", "history_state", "history_gap"] {
        let count:i64=ingest.db().conn().query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row|row.get(0)).unwrap();
        assert_eq!(count,0,"old page transaction must not leave {table}");
    }
    }
    fixture.core.shutdown().await;
}

#[tokio::test]
async fn final_history_close_veto_rolls_back_page_cursor_stub_and_gap_with_account_retained() {
    let fixture=shared_ingest().await;
    let history=History::new(&fixture.core, Platform::new(0,&[]),cfg(10));
    let ctx=history.ctx(&chat()).await.unwrap();
    let result=history.work(&ctx, |_,ingest,owner,stop| {
        ingest.apply_history_page_owned("fake","acc","c1",None,&[message("c1",1)],
            Some(Some("cursor")),owner,stop,None,|conn,conv,now| {
                ch_db::insert_history_gap(conn,&ch_db::types::HistoryGapRow {
                    conversation_id:conv,after_message_id:mid(1),created_at:now,..Default::default()
                })?;
                stop.cancel();
                Ok(())
            })?;
        Ok::<_,HistoryError>(())
    }).await;
    assert!(result.is_err());
    {
    let ingest=fixture.lock().unwrap();
    assert!(ch_db::get_account(ingest.db().conn(),"acc").unwrap().is_some());
    for table in ["message","conversation","history_state","history_gap"] {
        let count:i64=ingest.db().conn().query_row(&format!("SELECT COUNT(*) FROM {table}"),[],|r|r.get(0)).unwrap();
        assert_eq!(count,0,"final veto must roll back {table}");
    }
    }
    history.close(); history.drain().await; fixture.core.shutdown().await;
}

#[cfg(target_os="linux")]
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn actual_history_page_holds_reference_gate_after_its_caller_disappears() {
    let fixture=shared_ingest().await;
    let history=History::new(&fixture.core,Platform::new(0,&[]),cfg(10));
    let ctx=history.ctx(&chat()).await.unwrap();
    let (entered_tx,entered_rx)=tokio::sync::oneshot::channel();
    let (release_tx,release_rx)=std::sync::mpsc::sync_channel(1);
    let caller={let history=history.clone();tokio::spawn(async move {
        history.work(&ctx,move|_,ingest,owner,stop| {
            ingest.apply_history_page_owned("fake","acc","c1",None,&[message("c1",1)],
                None,owner,stop,None,move|_,_,_| {
                    let _=entered_tx.send(());release_rx.recv().unwrap();Ok(())
                })?;
            Ok::<_,HistoryError>(())
        }).await
    })};
    entered_rx.await.unwrap();
    caller.abort();assert!(caller.await.unwrap_err().is_cancelled());
    let queue=fixture.core.ingest().reference_queue();
    let mut exclusive=Box::pin(queue.exclusive_for_test());
    assert!(tokio::time::timeout(Duration::from_millis(30),&mut exclusive).await.is_err(),
        "lost waiter cannot release the real history worker's metadata scope");
    release_tx.send(()).unwrap();
    let guard=tokio::time::timeout(Duration::from_secs(2),exclusive).await.unwrap();
    {
        let ingest=fixture.lock().unwrap();
        let count:i64=ingest.db().conn().query_row("SELECT COUNT(*) FROM message",[],|r|r.get(0)).unwrap();
        assert_eq!(count,1,"the admitted real page finishes exactly once");
    }
    drop(guard);history.close();history.drain().await;fixture.core.shutdown().await;
}

#[cfg(target_os="linux")]
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn queued_actual_history_worker_rechecks_close_before_db_and_remains_drainable() {
    let fixture=shared_ingest().await;
    let history=History::new(&fixture.core,Platform::new(0,&[]),cfg(10));
    let queue=fixture.core.ingest().reference_queue();
    let guard=queue.exclusive_for_test().await;
    let called=Arc::new(std::sync::atomic::AtomicBool::new(false));
    let caller={let history=history.clone();let called=called.clone();tokio::spawn(async move {
        history.global_read(move|_| {called.store(true,std::sync::atomic::Ordering::SeqCst);Ok(())}).await
    })};
    tokio::time::timeout(Duration::from_secs(2),async {
        while queue.waiting_for_test()==0 {tokio::task::yield_now().await;}
    }).await.unwrap();
    // The real queued closure has not taken the shared ingest mutex.
    assert!(history.0.ingest.try_lock().is_ok());
    caller.abort();assert!(caller.await.unwrap_err().is_cancelled());history.close();
    let mut drain=Box::pin(history.drain());
    assert!(tokio::time::timeout(Duration::from_millis(30),&mut drain).await.is_err());
    assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
    drop(guard);tokio::time::timeout(Duration::from_secs(2),drain).await.unwrap();
    assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
    fixture.core.shutdown().await;
}

// Exact cache navigation has no native path at all, including capabilities.
struct NoCachedNative;
#[async_trait]
impl PluginApi for NoCachedNative {
    fn capabilities(&self, _: &str) -> Option<Arc<Capabilities>> { panic!("cached navigation queried native capabilities") }
    async fn call(&self, _: &str, method: &str, _: Value) -> Result<Value, HostError> {
        panic!("cached navigation dispatched native method {method}")
    }
}

fn cached_history(fixture: &Fixture) -> History {
    History::with_bus(&fixture.core, Arc::new(NoCachedNative), cfg(50), fixture.core.bus().clone())
}

fn cached_reached_start(fixture: &Fixture, topic_id: &str, value: bool) {
    let ingest = fixture.lock().unwrap();
    let conn = ingest.db().conn();
    let conv = ch_db::conversation_rowid(conn, "acc", "c1").unwrap().unwrap();
    ch_db::set_history_state(conn, &ch_db::types::HistoryStateRow {
        conversation_id: conv, topic_id: topic_id.into(), reached_start: value,
        ..Default::default()
    }).unwrap();
}

fn cached_gap(fixture: &Fixture, topic_id: &str, lower: usize, upper: Option<usize>) -> i64 {
    let ingest = fixture.lock().unwrap();
    let conn = ingest.db().conn();
    ch_db::insert_history_gap(conn, &ch_db::types::HistoryGapRow {
        conversation_id: ch_db::conversation_rowid(conn, "acc", "c1").unwrap().unwrap(),
        topic_id: topic_id.into(), after_message_id: mid(lower), before_message_id: upper.map(mid),
        cursor: Some("unchanged-cached-gap".into()), created_at: 77, ..Default::default()
    }).unwrap()
}

#[tokio::test]
async fn exact_cache_target_uses_row_key_ties_and_honest_bounds_without_writes_or_host() {
    let fixture = shared_ingest().await;
    live(&fixture, 0..7);
    {
        let ingest = fixture.lock().unwrap();
        ingest.db().conn().execute("UPDATE message SET sent_at=1", []).unwrap();
    }
    cached_reached_start(&fixture, "", true);
    let history = cached_history(&fixture);
    let owner = fixture.core.accounts().storage_observation_for("acc").await.unwrap();
    let changes_before: i64 = fixture.lock().unwrap().db().conn().query_row("SELECT total_changes()", [], |row| row.get(0)).unwrap();
    let mut bus = fixture.core.bus().subscribe();
    let page = history.open_cached_message_owned(&chat(), &mid(3), 5, &owner).await.unwrap();
    assert_eq!(page_ids(&page), ids(1..6));
    assert_eq!(page.target, Some(mid(3)));
    assert_eq!(page.owner_observation(), Some(&owner));
    assert_eq!(page.messages().filter(|row| row.message_id == mid(3)).count(), 1);
    assert!(page.more_older && page.more_newer);
    let exact = history.open_cached_message_owned(&chat(), &mid(3), 1, &owner).await.unwrap();
    assert_eq!(page_ids(&exact), ids(3..4));
    assert!(exact.more_older && exact.more_newer);
    let all = history.open_cached_message_owned(&chat(), &mid(3), 100, &owner).await.unwrap();
    assert_eq!(page_ids(&all), ids(0..7));
    assert!(!all.more_older && !all.more_newer);
    cached_reached_start(&fixture, "", false);
    let incomplete = history.open_cached_message_owned(&chat(), &mid(3), 100, &owner).await.unwrap();
    assert!(incomplete.more_older && !incomplete.more_newer, "a short local cache never certifies platform history start");
    // The only intervening write was the explicit test's reached_start change.
    let after_test_write: i64 = fixture.lock().unwrap().db().conn().query_row("SELECT total_changes()", [], |row| row.get(0)).unwrap();
    assert_eq!(after_test_write, changes_before + 1);
    assert!(matches!(bus.try_recv(), Err(tokio::sync::broadcast::error::TryRecvError::Empty)));
    history.close(); history.drain().await; fixture.core.shutdown().await;
}

#[tokio::test]
async fn exact_cache_scopes_gone_scheduled_local_and_deleted_rows_without_nearby_fallback() {
    let fixture = shared_ingest().await;
    live(&fixture, 0..5);
    let history = cached_history(&fixture);
    let owner = fixture.core.accounts().storage_observation_for("acc").await.unwrap();
    {
        let ingest = fixture.lock().unwrap(); let conn = ingest.db().conn();
        let conv = ch_db::conversation_rowid(conn, "acc", "c1").unwrap().unwrap();
        ch_db::insert_topic(conn, &ch_db::types::TopicRow { conversation_id: conv, topic_id: "topic-a".into(), ..Default::default() }).unwrap();
        ch_db::insert_topic(conn, &ch_db::types::TopicRow { conversation_id: conv, topic_id: "topic-b".into(), ..Default::default() }).unwrap();
        conn.execute("UPDATE message SET topic_id='topic-a' WHERE message_id=?1", [mid(1)]).unwrap();
        conn.execute("UPDATE message SET deleted_at=99 WHERE message_id=?1", [mid(2)]).unwrap();
        conn.execute("UPDATE message SET is_scheduled=1 WHERE message_id=?1", [mid(3)]).unwrap();
        conn.execute("UPDATE message SET message_id='local:exact-cache',delivery='failed' WHERE message_id=?1", [mid(4)]).unwrap();
    }
    let topic = chat().with_topic("topic-a");
    let topic_page = history.open_cached_message_owned(&topic, &mid(1), 50, &owner).await.unwrap();
    assert_eq!(page_ids(&topic_page), ids(1..2));
    assert_eq!(topic_page.target, Some(mid(1)));
    let whole = history.open_cached_message_owned(&chat(), &mid(1), 50, &owner).await.unwrap();
    assert_eq!(whole.messages().find(|row| row.message_id == mid(1)).unwrap().topic_id.as_deref(), Some("topic-a"));
    let deleted = history.open_cached_message_owned(&chat(), &mid(2), 50, &owner).await.unwrap();
    assert_eq!(deleted.messages().find(|row| row.message_id == mid(2)).unwrap().deleted_at, Some(99));
    let local = history.open_cached_message_owned(&chat(), "local:exact-cache", 50, &owner).await.unwrap();
    assert_eq!(local.target.as_deref(), Some("local:exact-cache"));
    assert_eq!(local.messages().find(|row| row.message_id == "local:exact-cache").unwrap().delivery.as_deref(), Some("failed"));
    for (scope, id) in [(chat(), "absent".to_owned()), (chat(), mid(3)), (topic.clone(), mid(0)),
        (chat().with_topic("topic-b"), mid(1)), (chat().with_topic("missing-topic"), mid(1)), (ChatKey::new("acc", "foreign-chat"), mid(1))]
    {
        assert!(matches!(history.open_cached_message_owned(&scope, &id, 50, &owner).await, Err(HistoryError::UnknownMessage(_))));
    }
    fixture.lock().unwrap().db().conn().execute("UPDATE topic SET is_gone=1 WHERE topic_id='topic-a'", []).unwrap();
    assert!(matches!(history.open_cached_message_owned(&topic, &mid(1), 50, &owner).await, Err(HistoryError::UnknownMessage(_))));
    fixture.lock().unwrap().db().conn().execute("UPDATE conversation SET is_gone=1 WHERE chat_id='c1'", []).unwrap();
    assert!(matches!(history.open_cached_message_owned(&chat(), &mid(0), 50, &owner).await, Err(HistoryError::UnknownMessage(_))));
    for limit in [0, 101, u32::MAX] { assert!(history.open_cached_message_owned(&chat(), &mid(0), limit, &owner).await.is_err()); }
    history.close(); history.drain().await; fixture.core.shutdown().await;
}

#[tokio::test]
async fn exact_cache_windows_stop_at_gap_edges_and_keep_sparse_target_with_one_marker() {
    let fixture = shared_ingest().await;
    live(&fixture, 0..10);
    cached_reached_start(&fixture, "", true);
    let gap = cached_gap(&fixture, "", 2, Some(7));
    let history = cached_history(&fixture);
    let owner = fixture.core.accounts().storage_observation_for("acc").await.unwrap();
    let low = history.open_cached_message_owned(&chat(), &mid(1), 100, &owner).await.unwrap();
    assert_eq!(page_ids(&low), ids(0..3));
    assert!(!low.more_older && low.more_newer);
    assert!(matches!(low.items.last(), Some(Item::Gap(marker)) if marker.gap_id == gap));
    let high = history.open_cached_message_owned(&chat(), &mid(8), 100, &owner).await.unwrap();
    assert_eq!(page_ids(&high), ids(7..10));
    assert!(high.more_older && !high.more_newer);
    assert!(matches!(high.items.first(), Some(Item::Gap(marker)) if marker.gap_id == gap));
    let sparse = history.open_cached_message_owned(&chat(), &mid(4), 100, &owner).await.unwrap();
    assert_eq!(page_ids(&sparse), ids(4..5));
    assert_eq!(sparse.target, Some(mid(4)));
    assert_eq!(sparse.gaps().map(|marker| marker.gap_id).collect::<Vec<_>>(), vec![gap]);
    assert!(sparse.more_older && sparse.more_newer);
    assert_eq!(gap_count(&fixture), 1, "navigation never fills or splits a gap");
    let edge = history.open_cached_message_owned(&chat(), &mid(2), 100, &owner).await.unwrap();
    assert_eq!(page_ids(&edge), ids(0..3));
    assert_eq!(edge.gaps().count(), 1);
    let edge = history.open_cached_message_owned(&chat(), &mid(7), 100, &owner).await.unwrap();
    assert_eq!(page_ids(&edge), ids(7..10));
    assert_eq!(edge.gaps().count(), 1);
    history.close(); history.drain().await; fixture.core.shutdown().await;
}

struct CachedReadGateInner {
    entered: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    released: Mutex<bool>,
    wake: std::sync::Condvar,
}
// Separate owner from callback's retained Arc: failure unwinding always releases
// the real blocking reader instead of hanging Tokio runtime destruction.
struct CachedReadGate(Arc<CachedReadGateInner>);
impl CachedReadGate {
    fn install(history: &History) -> (Self, tokio::sync::oneshot::Receiver<()>) {
        let (entered, receiver) = tokio::sync::oneshot::channel();
        let inner = Arc::new(CachedReadGateInner { entered: Mutex::new(Some(entered)), released: Mutex::new(false), wake: std::sync::Condvar::new() });
        let callback = inner.clone();
        *history.0.cached_read_checkpoint.lock().unwrap() = Some(Arc::new(move || {
            if let Some(sender) = callback.entered.lock().unwrap().take() { let _ = sender.send(()); }
            let released = callback.released.lock().unwrap();
            drop(callback.wake.wait_while(released, |released| !*released).unwrap());
        }));
        (Self(inner), receiver)
    }
    fn release(&self) {
        *self.0.released.lock().unwrap() = true;
        self.0.wake.notify_all();
    }
}
impl Drop for CachedReadGate { fn drop(&mut self) { self.release(); } }

#[tokio::test(flavor="multi_thread", worker_threads=2)]
async fn exact_cache_target_neighbors_and_gaps_share_one_real_wal_snapshot() {
    let fixture = shared_ingest().await;
    live(&fixture, 0..7);
    cached_reached_start(&fixture, "", true);
    let history = cached_history(&fixture);
    let owner = fixture.core.accounts().storage_observation_for("acc").await.unwrap();
    let (gate, entered) = CachedReadGate::install(&history);
    let caller = {
        let history = history.clone();
        tokio::spawn(async move { history.open_cached_message_owned(&chat(), &mid(3), 5, &owner).await })
    };
    tokio::time::timeout(Duration::from_secs(2), entered).await.unwrap().unwrap();
    // An independent real WAL writer commits after the actual target SELECT but
    // before its neighbor/gap SELECTs. The original snapshot must remain coherent.
    let writer = ch_db::Db::open(fixture.core.db_path()).unwrap();
    let tx = writer.conn().unchecked_transaction().unwrap();
    let conv = ch_db::conversation_rowid(&tx, "acc", "c1").unwrap().unwrap();
    tx.execute("UPDATE message SET text='concurrent changed target' WHERE message_id=?1", [mid(3)]).unwrap();
    tx.execute("UPDATE message SET text='concurrent changed neighbor' WHERE message_id=?1", [mid(2)]).unwrap();
    ch_db::insert_history_gap(&tx, &ch_db::types::HistoryGapRow {
        conversation_id: conv, after_message_id: mid(1), before_message_id: Some(mid(5)), ..Default::default()
    }).unwrap();
    tx.commit().unwrap();
    gate.release();
    let page = tokio::time::timeout(Duration::from_secs(2), caller).await.unwrap().unwrap().unwrap();
    assert_eq!(page_ids(&page), ids(1..6));
    assert_eq!(page.target, Some(mid(3)));
    assert_eq!(page.gaps().count(), 0, "later gap commit cannot contaminate the target's original SQL snapshot");
    assert_eq!(page.messages().find(|row| row.message_id == mid(3)).unwrap().text.as_deref(), Some("message 3"));
    assert_eq!(page.messages().find(|row| row.message_id == mid(2)).unwrap().text.as_deref(), Some("message 2"));
    *history.0.cached_read_checkpoint.lock().unwrap() = None;
    let owner = fixture.core.accounts().storage_observation_for("acc").await.unwrap();
    let fresh = history.open_cached_message_owned(&chat(), &mid(3), 5, &owner).await.unwrap();
    assert_eq!(page_ids(&fresh), ids(3..4));
    assert_eq!(fresh.gaps().count(), 1);
    assert_eq!(fresh.messages().next().unwrap().text.as_deref(), Some("concurrent changed target"));
    history.close(); history.drain().await; fixture.core.shutdown().await;
}

#[tokio::test]
async fn exact_cache_read_allows_stopped_disabled_ghost_owner_but_never_foreign_or_recreated_owner() {
    let fixture = shared_ingest().await;
    fixture.lock().unwrap().db().conn().execute("UPDATE account SET created_at=1", []).unwrap();
    live(&fixture, 0..3);
    let history = cached_history(&fixture);
    let old = fixture.core.accounts().storage_observation_for("acc").await.unwrap();
    fixture.core.accounts().set_spec_defaults(crate::runtime::SpecDefaults { ghost: true, ..Default::default() });
    fixture.core.accounts().set_enabled("acc", false).await.unwrap();
    let page = history.open_cached_message_owned(&chat(), &mid(1), 50, &old).await.unwrap();
    assert_eq!(page.target, Some(mid(1)), "cache reads need storage ownership, not a running/enabled RPC account");
    assert_eq!(page.owner_observation(), Some(&old));
    let other = shared_ingest().await;
    let foreign = other.core.accounts().storage_observation_for("acc").await.unwrap();
    assert!(matches!(history.open_cached_message_owned(&chat(), &mid(1), 50, &foreign).await, Err(HistoryError::UnknownAccount(_))));
    assert!(matches!(history.open_cached_message_owned(&ChatKey::new("other", "c1"), &mid(1), 50, &old).await, Err(HistoryError::UnknownAccount(_))));
    fixture.core.accounts().remove("acc").await.unwrap();
    fixture.core.accounts().add(NewAccount::new("fake").id("acc").no_start()).await.unwrap();
    fixture.lock().unwrap().db().conn().execute("UPDATE account SET created_at=1", []).unwrap();
    live(&fixture, 0..3);
    let fresh = fixture.core.accounts().storage_observation_for("acc").await.unwrap();
    assert_eq!(old.owner().created_at, fresh.owner().created_at);
    assert_ne!(old, fresh, "equal timestamps cannot replace original Accounts generation");
    assert!(matches!(history.open_cached_message_owned(&chat(), &mid(1), 50, &old).await, Err(HistoryError::UnknownAccount(_))));
    assert_eq!(history.open_cached_message_owned(&chat(), &mid(1), 50, &fresh).await.unwrap().target, Some(mid(1)));
    history.close(); history.drain().await; fixture.core.shutdown().await; other.core.shutdown().await;
}

#[tokio::test(flavor="multi_thread", worker_threads=2)]
async fn detached_exact_cache_sql_retains_actual_storage_and_history_drain_after_close() {
    let fixture = shared_ingest().await;
    live(&fixture, 0..7);
    let history = cached_history(&fixture);
    let owner = fixture.core.accounts().storage_observation_for("acc").await.unwrap();
    let observed = owner.clone();
    let (gate, entered) = CachedReadGate::install(&history);
    let caller = {
        let history = history.clone();
        tokio::spawn(async move { history.open_cached_message_owned(&chat(), &mid(3), 5, &owner).await })
    };
    tokio::time::timeout(Duration::from_secs(2), entered).await.unwrap().unwrap();
    caller.abort(); assert!(caller.await.unwrap_err().is_cancelled());
    let removal = { let accounts = fixture.core.accounts().clone(); tokio::spawn(async move { accounts.remove("acc").await }) };
    tokio::time::timeout(Duration::from_secs(2), observed.revocation().cancelled()).await.unwrap();
    assert!(!removal.is_finished(), "lost waiter cannot release the real SQL closure's original storage binding");
    history.close();
    let first_drain = { let history = history.clone(); tokio::spawn(async move { history.drain().await }) };
    tokio::task::yield_now().await;
    assert!(!first_drain.is_finished(), "actual SQL has not settled");
    first_drain.abort(); assert!(first_drain.await.unwrap_err().is_cancelled());
    let mut drain = Box::pin(history.drain());
    assert!(tokio::time::timeout(Duration::from_millis(30), &mut drain).await.is_err(), "cancelled shutdown waiting is not actual completion");
    gate.release();
    tokio::time::timeout(Duration::from_secs(2), drain).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), removal).await.unwrap().unwrap().unwrap();
    assert!(history.open_cached_message_owned(&chat(), &mid(3), 5, &observed).await.is_err());
    fixture.core.shutdown().await;
}

#[tokio::test(flavor="multi_thread", worker_threads=2)]
async fn exact_cache_read_rechecks_history_close_after_target_sql_without_publishing_a_page() {
    let fixture = shared_ingest().await;
    live(&fixture, 0..3);
    let history = cached_history(&fixture);
    let owner = fixture.core.accounts().storage_observation_for("acc").await.unwrap();
    let (gate, entered) = CachedReadGate::install(&history);
    let caller = {
        let history = history.clone();
        tokio::spawn(async move { history.open_cached_message_owned(&chat(), &mid(1), 3, &owner).await })
    };
    tokio::time::timeout(Duration::from_secs(2), entered).await.unwrap().unwrap();
    history.close();
    gate.release();
    let result = tokio::time::timeout(Duration::from_secs(2), caller).await.unwrap().unwrap();
    assert!(matches!(result, Err(HistoryError::UnknownAccount(_))));
    history.drain().await;
    {
        let ingest = fixture.lock().unwrap();
        assert!(ch_db::get_message(ingest.db().conn(), ch_db::conversation_rowid(ingest.db().conn(), "acc", "c1").unwrap().unwrap(), &mid(1)).unwrap().is_some());
    }
    fixture.core.shutdown().await;
}

fn numeric_message(id:usize)->Message {let mut m=message("c1",id);m.id=id.to_string();m}
fn seed_numeric(fixture:&Fixture) {
    let event=Event::from_params("messages.upsert",json!({"account_id":"acc","messages":[numeric_message(1),numeric_message(2),numeric_message(5)]})).unwrap().unwrap();
    fixture.lock().unwrap().apply("fake",event).unwrap();
}
fn synthetic_clear(fixture:&Fixture,boundary:i32) {
    let ingest=fixture.lock().unwrap();let conn=ingest.db().conn();let c=ch_db::conversation_rowid(conn,"acc","c1").unwrap().unwrap();
    let original=ch_db::history_generation(conn,c).unwrap();let tx=ingest.db().transaction().unwrap();ch_db::clear_history_in_transaction(&tx,&original,boundary).unwrap();tx.commit().unwrap();
}
struct HeldClearPage {entered:tokio::sync::Notify,release:tokio::sync::Notify,calls:std::sync::atomic::AtomicUsize}
#[async_trait]
impl PluginApi for HeldClearPage {
    fn capabilities(&self,_:&str)->Option<Arc<Capabilities>> {
        let mut caps=Capabilities::new();caps.enable("history.fill_gap");caps.enable("history.jump_to_date");Some(Arc::new(caps))
    }
    async fn call(&self,_:&str,method:&str,_:Value)->Result<Value,HostError> {
        if self.calls.fetch_add(1,std::sync::atomic::Ordering::SeqCst)==0 {self.entered.notify_one();self.release.notified().await;}
        Ok(if method=="history.around" {json!({"messages":[numeric_message(1),numeric_message(9)],"older_cursor":"remote-older","newer_cursor":"remote-newer"})}
            else {json!({"messages":[numeric_message(1),numeric_message(9)],"next_cursor":"remote-cursor"})})
    }
}

#[tokio::test]
async fn clear_generation_rejects_delayed_recent_around_and_gap_pages_in_actual_original_writer() {
    for mode in ["recent","around","gap"] {
        let fixture=shared_ingest().await;seed_numeric(&fixture);
        let gap={let ingest=fixture.lock().unwrap();let c=ch_db::conversation_rowid(ingest.db().conn(),"acc","c1").unwrap().unwrap();
            ch_db::insert_history_gap(ingest.db().conn(),&ch_db::HistoryGapRow {conversation_id:c,after_message_id:"2".into(),before_message_id:Some("5".into()),cursor:Some("fill:original-gap".into()),..Default::default()}).unwrap()};
        let api=Arc::new(HeldClearPage {entered:Default::default(),release:Default::default(),calls:Default::default()});let history=History::new(&fixture.core,api.clone(),cfg(10));
        let caller={let history=history.clone();tokio::spawn(async move {
            match mode {
                "recent"=>history.refresh(&chat(),10).await.map(|_|()),
                "gap"=>history.fill_gap(&chat(),gap).await.map(|_|()),
                _=>{let captured=history.ctx(&chat()).await?;let ctx=history.serial(&captured,&chat()).await?;
                    history.around_inner(&ctx,&chat(),at(3),super::Hole::Bottom(None)).await},
            }
        })};
        api.entered.notified().await;synthetic_clear(&fixture,2);api.release.notify_one();
        assert!(caller.await.unwrap().is_err(),"{mode} adopted an older generation");
        {let ingest=fixture.lock().unwrap();let c=ch_db::conversation_rowid(ingest.db().conn(),"acc","c1").unwrap().unwrap();
            assert!(ch_db::get_message(ingest.db().conn(),c,"1").unwrap().is_none());assert!(ch_db::get_message(ingest.db().conn(),c,"9").unwrap().is_none());
            assert!(ch_db::get_message(ingest.db().conn(),c,"5").unwrap().is_some());assert!(ch_db::get_history_state(ingest.db().conn(),c,"").unwrap().is_none());
            assert!(ch_db::list_history_gaps(ingest.db().conn(),c,"").unwrap().is_empty());}
        let current=history.open(&chat(),10).await.unwrap();assert_eq!(current.history_generation().unwrap().generation,1);assert_eq!(current.message_ids(),vec!["5"]);
        let fresh=history.refresh(&chat(),10).await.unwrap();assert!(fresh.message_ids().contains(&"9"));assert!(!fresh.message_ids().contains(&"1"));
    }
}

#[tokio::test]
async fn stale_page_generation_vetoes_search_media_and_cached_projection_after_clear() {
    let fixture=shared_ingest().await;seed_numeric(&fixture);let history=History::new(&fixture.core,Platform::new(0,&[]),cfg(10));
    let old=history.open(&chat(),10).await.unwrap();let epoch=old.history_generation().unwrap().clone();let owner=old.owner_observation().unwrap().clone();
    let search=crate::search::search(fixture.lock().unwrap().db().conn(),&crate::search::SearchRequest {query:"message".into(),..Default::default()}).unwrap();
    assert!(search.generations.contains(&epoch));synthetic_clear(&fixture,2);
    let lease=history.projection_lease(&owner).await.unwrap();
    {let ingest=fixture.lock().unwrap();assert!(lease.check_generation(ingest.db().conn(),&epoch).is_err());
        for original in &search.generations {assert!(ch_db::check_history_generation(ingest.db().conn(),original).is_err());}}
    assert!(history.open_cached_message_owned(&chat(),"1",10,&owner).await.is_err());
    let current=history.open_cached_message_owned(&chat(),"5",10,&owner).await.unwrap();assert_eq!(current.history_generation().unwrap().generation,1);
}

#[tokio::test]
async fn dropped_original_history_caller_retains_actual_writer_and_serial_until_clear_can_linearize() {
    let fixture=shared_ingest().await;seed_numeric(&fixture);let history=History::new(&fixture.core,Platform::new(0,&[]),cfg(10));
    let captured=history.ctx(&chat()).await.unwrap();let check_ctx=captured.clone();let generation=captured.generation.clone();
    let (entered_tx,entered_rx)=tokio::sync::oneshot::channel();let (release_tx,release_rx)=std::sync::mpsc::sync_channel(1);
    let caller={let history=history.clone();tokio::spawn(async move {
        let ctx=history.serial(&captured,&chat()).await?;
        history.work(&ctx,move|_,ingest,owner,stop| {
            ingest.apply_history_page_owned("fake","acc","c1",None,&[numeric_message(9)],Some(Some("owned-cursor")),owner,stop,generation.as_ref(),move|conn,conv,now| {
                ch_db::insert_history_gap(conn,&ch_db::HistoryGapRow {conversation_id:conv,after_message_id:"5".into(),before_message_id:Some("9".into()),created_at:now,..Default::default()})?;
                let _=entered_tx.send(());release_rx.recv().unwrap();Ok(())
            })?;Ok::<_,HistoryError>(())
        }).await
    })};
    entered_rx.await.unwrap();caller.abort();assert!(caller.await.unwrap_err().is_cancelled());
    let clear={let sink=fixture.core.ingest().clone();tokio::spawn(async move {
        sink.with_ingest(|ingest| {
            let conn=ingest.db().conn();let c=ch_db::conversation_rowid(conn,"acc","c1").unwrap().unwrap();let epoch=ch_db::history_generation(conn,c).unwrap();
            let tx=ingest.db().transaction().unwrap();ch_db::clear_history_in_transaction(&tx,&epoch,10).unwrap();tx.commit().unwrap();
        }).await.unwrap();
    })};
    tokio::task::yield_now().await;assert!(!clear.is_finished());
    assert!(history.chat_lock(&check_ctx,&chat()).try_lock().is_err());
    release_tx.send(()).unwrap();clear.await.unwrap();history.drain().await;
    {let ingest=fixture.lock().unwrap();let c=ch_db::conversation_rowid(ingest.db().conn(),"acc","c1").unwrap().unwrap();
        assert_eq!(ch_db::history_generation(ingest.db().conn(),c).unwrap().generation,1);assert!(ch_db::get_message(ingest.db().conn(),c,"9").unwrap().is_none());
        assert!(ch_db::get_history_state(ingest.db().conn(),c,"").unwrap().is_none());assert!(ch_db::list_history_gaps(ingest.db().conn(),c,"").unwrap().is_empty());}
}
