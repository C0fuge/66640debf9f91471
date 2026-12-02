use super::*;
use std::{sync::mpsc, time::{Duration, Instant}};

#[test]
fn retained_reader_waits_for_actual_quiescence_bookkeeping_but_not_retirement() {
    let temp=tempfile::tempdir().unwrap();
    let directory=Arc::new(DataDirectoryLock::acquire(temp.path()).unwrap());
    let issuer=Arc::new(());let readers=Arc::new(ReaderSet::new());
    readers.bind_directory(&directory,temp.path(),&issuer).unwrap();
    let original=readers.enter().unwrap();let original_cohort=original.cohort().unwrap();
    // Pause the actual last-reader Drop while it holds the genuine empty-reader
    // write guard and original kernel owner, before publishing its epoch.
    let latest=readers.epochs.latest.lock().unwrap();
    let closing=std::thread::spawn(move||drop(original));
    let deadline=Instant::now()+Duration::from_secs(5);
    while readers.gate.clone().try_read_owned().is_ok() {
        assert!(Instant::now()<deadline,"the original reader did not reach quiescence");
        std::thread::yield_now();
    }
    let (started_tx,started_rx)=mpsc::channel();let (result_tx,result_rx)=mpsc::channel();
    let entering=readers.clone();
    let worker=std::thread::spawn(move|| {
        started_tx.send(()).unwrap();
        result_tx.send(entering.enter()).unwrap();
    });
    started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    // There is no send retry: this single real reader entry must wait through
    // the Drop's bookkeeping, rather than returning a terminal Busy refusal.
    assert!(matches!(result_rx.recv_timeout(Duration::from_millis(50)),Err(mpsc::RecvTimeoutError::Timeout)));
    drop(latest);closing.join().unwrap();
    let current=result_rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();worker.join().unwrap();
    assert!(original_cohort.closed().is_some());
    let current_cohort=current.cohort().unwrap();
    assert!(current_cohort.closed().is_none(),"the new reader is outside the earlier quiescent epoch");
    assert!(matches!(readers.exclude_bound(&issuer),Err(Error::Busy)));
    assert!(DataDirectoryLock::acquire(temp.path()).is_err(),"actual original kernel ownership remains held");
    drop(current);assert!(current_cohort.closed().is_some());
    let excluded=readers.exclude_bound(&issuer).unwrap();
    assert!(matches!(readers.enter(),Err(Error::Busy)),"actual retirement exclusion remains a refusal");
    drop(excluded);
    readers.close();assert!(matches!(readers.enter(),Err(Error::Cancelled)));
}
