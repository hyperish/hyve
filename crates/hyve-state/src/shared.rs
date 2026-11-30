//! Shared values keep the reactive graph thread-affine. A graph that reads a
//! shared value tracks a local node, and writers wake its event loop.
use super::{Kind, NodeId, Runtime, Signal};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, RwLock, TryLockError, Weak};
use std::thread::ThreadId;

type Wake = Arc<dyn Fn() + Send + Sync>;
type Subscribers = HashMap<u32, (NodeId, Weak<Inbox>)>;

#[derive(Default)]
struct Pending {
    // Disposal takes precedence over any unprocessed change.
    nodes: HashMap<NodeId, bool>,
    next_wake: u64,
    wakes: HashMap<u64, Wake>,
}

#[derive(Default)]
struct Inbox(Mutex<Pending>);

impl Inbox {
    fn post(&self, id: NodeId, dispose: bool) {
        let wakes: Vec<_> = {
            let mut pending = self.0.lock().expect("shared signal inbox");
            let was_empty = pending.nodes.is_empty();
            *pending.nodes.entry(id).or_default() |= dispose;
            if !was_empty {
                return;
            }
            pending.wakes.values().cloned().collect()
        };
        for wake in wakes {
            wake();
        }
    }
}

thread_local! {
    static INBOX: Arc<Inbox> = Arc::default();
    static HELD: RefCell<Vec<Held>> = const { RefCell::new(Vec::new()) };
}

/// Keeps a host's cross-thread wake callback registered for its lifetime.
pub struct SharedWake {
    inbox: Arc<Inbox>,
    key: u64,
}

impl Drop for SharedWake {
    fn drop(&mut self) {
        let removed = self
            .inbox
            .0
            .lock()
            .expect("shared signal inbox")
            .wakes
            .remove(&self.key);
        drop(removed);
    }
}

/// Registers an event-loop wake for this thread. The callback may run on a
/// writer thread and should schedule [`drain_shared_updates`] on this thread.
pub fn on_shared_wake(wake: impl Fn() + Send + Sync + 'static) -> SharedWake {
    let wake: Wake = Arc::new(wake);
    INBOX.with(|inbox| {
        let (key, ready) = {
            let mut p = inbox.0.lock().expect("shared signal inbox");
            let key = p.next_wake;
            p.next_wake = key
                .checked_add(1)
                .expect("shared signal wake IDs exhausted");
            p.wakes.insert(key, wake.clone());
            (key, !p.nodes.is_empty())
        };
        if ready {
            wake();
        }
        SharedWake {
            inbox: inbox.clone(),
            key,
        }
    })
}

/// Runs pending cross-thread invalidations and their effects on this thread.
/// Multiple writes to a signal before this call produce one invalidation.
pub fn drain_shared_updates() -> bool {
    let nodes = INBOX.with(|i| std::mem::take(&mut i.0.lock().expect("shared signal inbox").nodes));
    if nodes.is_empty() {
        return false;
    }
    Runtime::with(|rt| {
        rt.batch(|| {
            for (id, dispose) in nodes {
                if rt.is_alive(id) {
                    if dispose {
                        rt.dispose_node(id);
                    } else {
                        rt.notify(id);
                    }
                }
            }
        })
    });
    true
}

struct Record {
    value: Box<dyn Any + Send + Sync>,
    subscribers: Mutex<Option<Subscribers>>,
    /// Updates waiting for the value; new top-level reads let them go first.
    writers: AtomicUsize,
}

type Registry = HashMap<NodeId, Arc<Record>>;
static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(Mutex::default);

fn expired() -> ! {
    panic!("hyve-state: a shared signal was used after its owner was disposed")
}

fn get(id: NodeId) -> Arc<Record> {
    let found = REGISTRY
        .lock()
        .expect("shared signal registry")
        .get(&id)
        .cloned();
    found.unwrap_or_else(|| expired())
}

struct Registration(Cell<Option<NodeId>>);
impl Drop for Registration {
    fn drop(&mut self) {
        if let Some(id) = self.0.get() {
            retire(id, false);
        }
    }
}

/// Creates an owner-scoped [`Signal`] usable on multiple threads. The
/// constructor [`super::signal`] keeps ordinary UI state thread-local.
pub fn shared_signal<T: Send + Sync + 'static>(value: T) -> Signal<T> {
    let registration = Rc::new(Registration(Cell::new(None)));
    let id = Runtime::with(|rt| rt.create(Kind::Signal, Some(registration.clone()), None));
    registration.0.set(Some(id));
    let subscriber = INBOX.with(Arc::downgrade);
    let record = Record {
        value: Box::new(RwLock::new(value)),
        subscribers: Mutex::new(Some(HashMap::from([(id.runtime, (id, subscriber))]))),
        writers: AtomicUsize::new(0),
    };
    REGISTRY
        .lock()
        .expect("shared signal registry")
        .insert(id, Arc::new(record));
    Signal {
        id,
        shared: true,
        _marker: PhantomData,
    }
}

pub(super) fn is_alive(id: NodeId) -> bool {
    REGISTRY
        .lock()
        .expect("shared signal registry")
        .contains_key(&id)
}

fn retire(id: NodeId, include_origin: bool) {
    let record = REGISTRY.lock().expect("shared signal registry").remove(&id);
    if let Some(record) = record {
        let subscribers = record
            .subscribers
            .lock()
            .expect("shared signal observers")
            .take()
            .unwrap_or_default();
        for (_, (node, inbox)) in subscribers {
            if include_origin || node != id {
                if let Some(inbox) = inbox.upgrade() {
                    inbox.post(node, true);
                }
            }
        }
    }
}

pub(super) fn dispose(id: NodeId) {
    Runtime::with(|rt| {
        if rt.is_alive(id) {
            rt.dispose_node(id);
        } else {
            retire(id, true);
        }
    });
}

// Locking rules. Updates never queue inside the lock: they retry
// `try_write`, so a queued writer can never stop a thread from reading again
// a value it is already reading. New top-level reads let waiting updates go
// first so updates are not starved. A borrow nested inside another one waits
// like any other, and fails only when threads each hold a value the next one
// is waiting for, which would otherwise hang forever.

// The shared values this thread is borrowing, innermost last.
struct Held {
    key: usize,
    reading: bool,
}

/// Pops this thread's innermost borrow, also when the closure unwinds.
struct HeldGuard;
impl Drop for HeldGuard {
    fn drop(&mut self) {
        HELD.with(|held| {
            held.borrow_mut().pop();
        });
    }
}

fn hold(key: usize, reading: bool) -> HeldGuard {
    HELD.with(|held| held.borrow_mut().push(Held { key, reading }));
    HeldGuard
}

/// How this thread already borrows `key`: `Some(true)` reading,
/// `Some(false)` updating, `None` not at all.
fn held(key: usize) -> Option<bool> {
    HELD.with(|held| {
        held.borrow()
            .iter()
            .rev()
            .find(|h| h.key == key)
            .map(|h| h.reading)
    })
}

fn holding() -> Vec<usize> {
    HELD.with(|held| held.borrow().iter().map(|h| h.key).collect())
}

/// A thread waiting inside a nested borrow: what it holds and what it wants.
struct Wait {
    thread: ThreadId,
    holding: Vec<usize>,
    on: usize,
}

static WAITS: Mutex<Vec<Wait>> = Mutex::new(Vec::new());

// A waiting cycle seen this many consecutive times is a deadlock. A momentary
// one (a read about to be shared) clears on the next attempt.
const DEADLOCK_CHECKS: u32 = 200;

/// Whether `me`, holding `mine` and waiting for `on`, closes a cycle of
/// threads that each wait for a value another one holds.
fn waits_in_cycle(waits: &[Wait], me: ThreadId, mine: &[usize], on: usize) -> bool {
    let mut wanted = vec![on];
    let mut visited = vec![me];
    while let Some(lock) = wanted.pop() {
        for w in waits {
            if visited.contains(&w.thread) || !w.holding.contains(&lock) {
                continue;
            }
            if mine.contains(&w.on) {
                return true;
            }
            visited.push(w.thread);
            wanted.push(w.on);
        }
    }
    false
}

fn backoff(attempt: u32) {
    if attempt < 64 {
        std::hint::spin_loop();
        std::thread::yield_now();
    } else {
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::sleep(std::time::Duration::from_micros(50));
        #[cfg(target_arch = "wasm32")]
        std::thread::yield_now();
    }
}

/// Retries `try_lock` until it succeeds. While this thread holds other
/// values (`mine`), it also watches for a waiting cycle and fails instead of
/// hanging.
fn retry<G>(key: usize, mine: &[usize], try_lock: impl Fn() -> Result<G, TryLockError<G>>) -> G {
    let me = std::thread::current().id();
    let mut registered = false;
    let mut cycle_checks = 0;
    let mut attempt = 0;
    let guard = loop {
        match try_lock() {
            Ok(guard) => break guard,
            Err(TryLockError::Poisoned(e)) => break e.into_inner(),
            Err(TryLockError::WouldBlock) => {}
        }
        if !mine.is_empty() {
            let mut waits = WAITS.lock().unwrap_or_else(PoisonError::into_inner);
            if !registered {
                waits.push(Wait {
                    thread: me,
                    holding: mine.to_vec(),
                    on: key,
                });
                registered = true;
            }
            if waits_in_cycle(&waits, me, mine, key) {
                cycle_checks += 1;
            } else {
                cycle_checks = 0;
            }
            if cycle_checks >= DEADLOCK_CHECKS {
                waits.retain(|w| w.thread != me);
                drop(waits);
                panic!(
                    "hyve-state: shared signals borrowed in opposite orders on two threads; \
                     each waits for a value the other holds"
                );
            }
        }
        backoff(attempt);
        attempt = attempt.saturating_add(1);
    };
    if registered {
        WAITS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|w| w.thread != me);
    }
    guard
}

/// Counts this thread as a waiting writer until it holds the lock.
struct Writing<'a>(&'a AtomicUsize);
impl Drop for Writing<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

impl Record {
    fn track(&self, rt: &Runtime) {
        if !rt.observing() {
            return;
        }
        let node = {
            let mut state = self.subscribers.lock().expect("shared signal observers");
            let Some(subscribers) = state.as_mut() else {
                drop(state);
                expired()
            };
            subscribers
                .entry(rt.id)
                .or_insert_with(|| (rt.mirror(), INBOX.with(Arc::downgrade)))
                .0
        };
        rt.read(node, true);
    }

    fn lock<T: 'static>(&self) -> &RwLock<T> {
        self.value
            .downcast_ref()
            .expect("shared signal type mismatch")
    }
}

pub(super) fn read<T: 'static, R>(id: NodeId, track: bool, f: impl FnOnce(&T) -> R) -> R {
    let record = get(id);
    if track {
        Runtime::with(|rt| record.track(rt));
    }
    let lock = record.lock::<T>();
    let key = lock as *const RwLock<T> as usize;
    let mine = holding();
    let value = match held(key) {
        // Reading again what this thread already reads: no writer can hold
        // or queue on the lock, so this only waits out other readers being
        // admitted.
        Some(true) => retry(key, &[], || lock.try_read()),
        Some(false) => panic!(
            "hyve-state: conflicting nested shared signal borrow: this thread is updating the value"
        ),
        None if mine.is_empty() => {
            let mut attempt = 0;
            while record.writers.load(Ordering::Acquire) != 0 {
                backoff(attempt);
                attempt = attempt.saturating_add(1);
            }
            lock.read().unwrap_or_else(PoisonError::into_inner)
        }
        None => retry(key, &mine, || lock.try_read()),
    };
    let _held = hold(key, true);
    f(&value)
}

pub(super) fn update<T: 'static>(id: NodeId, f: impl FnOnce(&mut T)) {
    let record = get(id);
    let lock = record.lock::<T>();
    let key = lock as *const RwLock<T> as usize;
    if held(key).is_some() {
        panic!(
            "hyve-state: conflicting nested shared signal borrow: this thread is borrowing the value"
        );
    }
    {
        let mut value = {
            record.writers.fetch_add(1, Ordering::AcqRel);
            let _writing = Writing(&record.writers);
            retry(key, &holding(), || lock.try_write())
        };
        let _held = hold(key, false);
        f(&mut value);
    }
    let targets: Vec<_> = {
        let mut state = record.subscribers.lock().expect("shared signal observers");
        let Some(subscribers) = state.as_mut() else {
            return;
        };
        subscribers.retain(|_, (_, inbox)| inbox.strong_count() != 0);
        subscribers.values().cloned().collect()
    };
    Runtime::with(|rt| {
        for (node, inbox) in targets {
            if node.runtime == rt.id {
                if rt.is_alive(node) {
                    rt.notify(node);
                }
            } else if let Some(inbox) = inbox.upgrade() {
                inbox.post(node, false);
            }
        }
    });
}
