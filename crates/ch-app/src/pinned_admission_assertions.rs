//! Shared fixture assertion: narrow observation loss is not a cache update.
pub(super) fn only_pinned_admissions(
    events: &mut tokio::sync::broadcast::Receiver<crate::Invalidation>,
    account: &str,
    expected: usize,
) {
    let mut notices = 0;
    loop {
        match events.try_recv() {
            Ok(crate::Invalidation::PinnedOrderInvalidated { account_id })
                if account_id == account => {
                    notices += 1;
                    assert!(notices <= expected, "duplicate original-admission notice");
                }
            Err(tokio::sync::broadcast::error::TryRecvError::Empty) => break,
            other => panic!("unexpected cache, scope or event result: {other:?}"),
        }
    }
    assert_eq!(notices, expected, "one notice per original App admission");
}
