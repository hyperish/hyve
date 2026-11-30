#![cfg(not(target_arch = "wasm32"))]
#![allow(missing_docs)]

use hyve_state::{
    Owner, Signal, drain_shared_updates, effect, memo, on_shared_wake, shared_signal,
};
use std::{cell::RefCell, rc::Rc, sync::mpsc, thread, time::Duration};

#[test]
fn concurrent_writes_wake_each_observing_thread_and_preserve_owner_lifetime() {
    let owner = Owner::new();
    let value: Signal<u32> = owner.with(|| shared_signal(0));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let by_main = seen.clone();
    owner.with(|| {
        let doubled = memo(move || value() * 2);
        effect(move || by_main.borrow_mut().push(doubled()));
    });
    let (woke, wakes) = mpsc::channel();
    let _wake = on_shared_wake(move || woke.send(()).unwrap());
    let (ready, subscribed) = mpsc::channel();
    let (advance, wait) = mpsc::channel();
    let watcher = thread::spawn(move || {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        effect(move || log.borrow_mut().push(value()));
        ready.send(()).unwrap();
        wait.recv().unwrap();
        assert!(drain_shared_updates());
        assert_eq!(*seen.borrow(), [0, 400]);
        ready.send(()).unwrap();
        wait.recv().unwrap();
        assert!(drain_shared_updates());
        assert!(!value.is_alive());
    });
    subscribed.recv().unwrap();
    thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(move || {
                for _ in 0..100 {
                    value.update(|v| *v += 1);
                }
            });
        }
    });
    wakes.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(
        wakes.try_recv().is_err(),
        "writes coalesce into one event-loop wake"
    );
    assert!(drain_shared_updates());
    assert_eq!(*seen.borrow(), [0, 800]);
    advance.send(()).unwrap();
    subscribed.recv().unwrap();
    owner.dispose();
    assert!(!value.is_alive());
    advance.send(()).unwrap();
    watcher.join().unwrap();
    assert!(std::panic::catch_unwind(|| value.get()).is_err());
    assert_ne!(shared_signal(42), value);
}

#[test]
fn reads_inside_updates_and_disposal_from_a_worker() {
    let owner = Owner::new();
    let (a, b) = owner.with(|| (shared_signal(2), shared_signal(3)));
    let thread = thread::spawn(move || {
        a.update(|a| *a += b());
        assert_eq!(a(), 5);
        a.dispose();
        assert!(!a.is_alive());
    });
    thread.join().unwrap();
    drain_shared_updates();
    assert!(!a.is_alive());
    assert_eq!(b(), 3);
    owner.dispose();
    assert!(!b.is_alive());
}

/// A nested borrow waits for another thread that merely holds the other
/// signal; contention alone is not a conflict.
#[test]
fn nested_reads_wait_for_other_threads_instead_of_panicking() {
    let owner = Owner::new();
    let (x, y) = owner.with(|| (shared_signal(0u64), shared_signal(0u64)));
    let writer = thread::spawn(move || {
        for _ in 0..2_000 {
            y.update(|v| {
                thread::sleep(Duration::from_micros(20));
                *v += 1;
            });
        }
    });
    let reader = thread::spawn(move || {
        for _ in 0..2_000 {
            x.update(|v| *v += y.get_untracked() % 2);
            x.with_untracked(|_| y.with_untracked(|_| ()));
        }
    });
    reader.join().expect("contention is not a borrow conflict");
    writer.join().unwrap();
    assert_eq!(y.get_untracked(), 2_000);
    owner.dispose();
}

/// Two threads that each hold one signal and wait for the other's cannot
/// both proceed: one of them fails with a message instead of hanging.
#[test]
fn opposite_order_nested_borrows_fail_one_thread_instead_of_hanging() {
    let owner = Owner::new();
    let (x, y) = owner.with(|| (shared_signal(1u32), shared_signal(2u32)));
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let (done, results) = mpsc::channel();
    for (first, second) in [(x, y), (y, x)] {
        let (barrier, done) = (barrier.clone(), done.clone());
        thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                first.update(|v| {
                    barrier.wait();
                    *v += second.get_untracked();
                })
            }));
            done.send(r.map_err(|e| {
                e.downcast_ref::<String>()
                    .cloned()
                    .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default()
            }))
            .unwrap();
        });
    }
    let watchdog = Duration::from_secs(20);
    let a = results.recv_timeout(watchdog).expect("a thread hung");
    let b = results.recv_timeout(watchdog).expect("a thread hung");
    let failures: Vec<_> = [a, b].into_iter().filter_map(Result::err).collect();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("opposite orders"), "{}", failures[0]);
    owner.dispose();
}

/// Reading a signal again inside its own read needs no second lock; any
/// nested borrow that involves updating the same signal is a conflict.
#[test]
fn reentrant_reads_share_and_same_signal_updates_conflict() {
    let owner = Owner::new();
    let x = owner.with(|| shared_signal(5u32));
    assert_eq!(x.with_untracked(|a| *a + x.get_untracked()), 10);
    let nested_update = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        x.with_untracked(|_| x.set(1))
    }));
    assert!(nested_update.is_err());
    let read_in_update = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        x.update(|v| *v += x.get_untracked())
    }));
    assert!(read_in_update.is_err());
    assert_eq!(x.get_untracked(), 5);
    owner.dispose();
}
