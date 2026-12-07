use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use crate::poll::{Worker, lock};

use super::PATIENCE;

const LONG: Duration = Duration::from_secs(60);

#[test]
fn work_runs_on_the_named_thread() {
    let (done, finished) = mpsc::channel();
    let worker = Worker::start("notchbase-test-worker", Mutex::new(None), move |shift| {
        *lock(shift.state()) = std::thread::current().name().map(str::to_owned);
        done.send(()).unwrap();
    });
    finished.recv_timeout(PATIENCE).unwrap();
    assert_eq!(lock(worker.state()).as_deref(), Some("notchbase-test-worker"));
}

#[test]
fn nap_lasts_until_its_deadline() {
    let (done, slept) = mpsc::channel();
    let _worker = Worker::start("notchbase-test-nap", (), move |shift| {
        let began = Instant::now();
        let short = Duration::from_millis(15);
        shift.wait(shift.checkpoint(), Some(began + short));
        done.send(began.elapsed()).unwrap();
    });
    assert!(slept.recv_timeout(PATIENCE).unwrap() >= Duration::from_millis(15));
}

#[test]
fn passed_deadline_ends_nap_at_once() {
    let (done, slept) = mpsc::channel();
    let _worker = Worker::start("notchbase-test-past", (), move |shift| {
        shift.wait(shift.checkpoint(), Some(Instant::now()));
        done.send(()).unwrap();
    });
    slept.recv_timeout(PATIENCE).unwrap();
}

#[test]
fn wake_between_work_and_wait_is_retained() {
    let (checkpointed, ready) = mpsc::channel();
    let (proceed, wait_now) = mpsc::channel();
    let (done, woke) = mpsc::channel();
    let worker = Worker::start("notchbase-test-poke", (), move |shift| {
        let checkpoint = shift.checkpoint();
        checkpointed.send(shift.waker()).unwrap();
        wait_now.recv().unwrap();
        shift.wait(checkpoint, Some(Instant::now() + LONG));
        done.send(shift.on_duty()).unwrap();
    });
    let wake = ready.recv_timeout(PATIENCE).unwrap();
    wake();
    proceed.send(()).unwrap();
    assert_eq!(woke.recv_timeout(PATIENCE), Ok(true));
    drop(worker);
    wake();
}

#[test]
fn each_wait_uses_a_fresh_checkpoint_and_drop_stops_it() {
    let (ready, waiting) = mpsc::channel();
    let (done, woke) = mpsc::channel();
    let worker = Worker::start("notchbase-test-drop", Mutex::new(vec![1]), move |shift| {
        let first = shift.checkpoint();
        ready.send(()).unwrap();
        shift.wait(first, None);
        assert!(shift.on_duty());
        let second = shift.checkpoint();
        ready.send(()).unwrap();
        shift.wait(second, None);
        lock(shift.state()).push(2);
        done.send((shift.on_duty(), lock(shift.state()).clone())).unwrap();
    });
    waiting.recv_timeout(PATIENCE).unwrap();
    worker.wake();
    waiting.recv_timeout(PATIENCE).unwrap();
    assert!(matches!(woke.try_recv(), Err(mpsc::TryRecvError::Empty)));
    drop(worker);
    assert_eq!(woke.recv_timeout(PATIENCE), Ok((false, vec![1, 2])));
}
