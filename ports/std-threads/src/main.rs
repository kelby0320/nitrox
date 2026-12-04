//! Threads and locks, a line a check; a check that fails panics, ending the program crashed.

use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, Once, RwLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const ADDERS: usize = 4;
const ADDS: u64 = 20_000;
const ROUNDS: u32 = 2_000;
const READERS: usize = 3;
const WRITES: u64 = 500;
const CALLERS: usize = 8;
const DEEP: usize = 8;
/// Each deep thread's stack: eight of them are 1.5 GiB, which only pages taken as touched can give.
const DEEP_STACK: usize = 192 << 20;

static DROPPED: AtomicUsize = AtomicUsize::new(0);

/// A thread-local whose drop is counted.
struct Counted;

impl Drop for Counted {
    fn drop(&mut self) {
        DROPPED.fetch_add(1, Ordering::SeqCst);
    }
}

thread_local! {
    static MINE: RefCell<Option<Counted>> = const { RefCell::new(None) };
}

/// Give this thread a thread-local to drop at its end.
fn mark() {
    MINE.with(|mine| *mine.borrow_mut() = Some(Counted));
}

fn contended_mutex() -> usize {
    let total = Arc::new(Mutex::new(0u64));
    let adders: Vec<_> = (0..ADDERS)
        .map(|i| {
            let total = Arc::clone(&total);
            let name = format!("adder-{i}");
            thread::Builder::new()
                .name(name.clone())
                .spawn(move || {
                    mark();
                    assert_eq!(thread::current().name(), Some(name.as_str()));
                    for _ in 0..ADDS {
                        *total.lock().unwrap() += 1;
                    }
                })
                .unwrap()
        })
        .collect();
    adders.into_iter().for_each(|a| a.join().unwrap());
    let sum = *total.lock().unwrap();
    assert_eq!(sum, ADDERS as u64 * ADDS);
    println!("mutex: {ADDERS} named threads added {sum}");
    ADDERS
}

fn condvar_ping_pong() -> usize {
    let turn = Arc::new((Mutex::new(0u32), Condvar::new()));
    let theirs = Arc::clone(&turn);
    let other = thread::spawn(move || {
        mark();
        let (count, cv) = &*theirs;
        let mut n = count.lock().unwrap();
        loop {
            while *n % 2 == 0 && *n < 2 * ROUNDS {
                n = cv.wait(n).unwrap();
            }
            if *n >= 2 * ROUNDS {
                break;
            }
            *n += 1;
            cv.notify_one();
        }
    });
    let (count, cv) = &*turn;
    let mut n = count.lock().unwrap();
    while *n < 2 * ROUNDS {
        *n += 1;
        cv.notify_one();
        while *n % 2 == 1 {
            n = cv.wait(n).unwrap();
        }
    }
    drop(n);
    other.join().unwrap();
    println!("condvar: {ROUNDS} rounds there and back");
    1
}

fn readers_and_a_writer() -> usize {
    let both = Arc::new(RwLock::new((0u64, 0u64)));
    let readers: Vec<_> = (0..READERS)
        .map(|_| {
            let both = Arc::clone(&both);
            thread::spawn(move || {
                mark();
                loop {
                    let (a, b) = *both.read().unwrap();
                    assert_eq!(a, b, "a write seen half done");
                    if a == WRITES {
                        break;
                    }
                    thread::yield_now();
                }
            })
        })
        .collect();
    for _ in 0..WRITES {
        let mut w = both.write().unwrap();
        w.0 += 1;
        thread::yield_now();
        w.1 += 1;
    }
    readers.into_iter().for_each(|r| r.join().unwrap());
    println!("rwlock: {READERS} readers saw {WRITES} writes whole");
    READERS
}

fn once() -> usize {
    static ONCE: Once = Once::new();
    static RAN: AtomicUsize = AtomicUsize::new(0);
    let callers: Vec<_> = (0..CALLERS)
        .map(|_| {
            thread::spawn(|| {
                mark();
                ONCE.call_once(|| {
                    thread::sleep(Duration::from_millis(20));
                    RAN.fetch_add(1, Ordering::SeqCst);
                });
                assert_eq!(RAN.load(Ordering::SeqCst), 1, "past the Once before it ran");
            })
        })
        .collect();
    callers.into_iter().for_each(|c| c.join().unwrap());
    println!("once: ran once for {CALLERS} threads");
    CALLERS
}

fn timed_wait() {
    let (lock, cv, began) = (Mutex::new(()), Condvar::new(), Instant::now());
    let (_held, waited) = cv.wait_timeout(lock.lock().unwrap(), Duration::from_millis(30)).unwrap();
    assert!(waited.timed_out() && began.elapsed() >= Duration::from_millis(30), "{:?}", began.elapsed());
    let began = Instant::now();
    thread::sleep(Duration::from_millis(20));
    assert!(began.elapsed() >= Duration::from_millis(20), "slept {:?}", began.elapsed());
    thread::yield_now();
    println!("condvar: a 30 ms wait timed out no sooner; a 20 ms sleep slept as long; a yield returned");
}

/// How deep `depth` calls of a 4 KiB frame reach: each touches its own page of the stack.
fn recurse(depth: usize) -> usize {
    let frame = [depth as u8; 4096];
    if depth == 0 {
        std::hint::black_box(&frame)[0] as usize
    } else {
        recurse(depth - 1) + std::hint::black_box(&frame)[1] as usize
    }
}

fn deep_stacks() -> usize {
    let deep: Vec<_> = (0..DEEP)
        .map(|_| {
            thread::Builder::new()
                .stack_size(DEEP_STACK)
                .spawn(|| {
                    mark();
                    recurse(1024)
                })
                .unwrap()
        })
        .collect();
    let reached: usize = deep.into_iter().map(|d| d.join().unwrap()).sum();
    assert_eq!(reached, DEEP * (1..=1024).map(|d| d as u8 as usize).sum::<usize>());
    let least = thread::Builder::new().stack_size(0).spawn(|| recurse(8)).unwrap();
    assert_eq!(least.join().unwrap(), (1..=8).sum::<usize>());
    println!("stacks: {DEEP} threads at once on {} MiB each, 4 MiB deep; one asked for none, 32 KiB", DEEP_STACK >> 20);
    DEEP
}

fn detached() -> usize {
    let (said, heard) = mpsc::channel();
    let go = Arc::new((Mutex::new(false), Condvar::new()));
    let waiting = Arc::clone(&go);
    let running = said.clone();
    drop(thread::spawn(move || {
        let (ready, cv) = &*waiting;
        let mut ready = ready.lock().unwrap();
        while !*ready {
            ready = cv.wait(ready).unwrap();
        }
        mark();
        running.send("while it ran").unwrap();
    }));
    *go.0.lock().unwrap() = true;
    go.1.notify_one();
    assert_eq!(heard.recv().unwrap(), "while it ran");
    let after = thread::spawn(move || {
        mark();
        said.send("after it ran").unwrap();
    });
    assert_eq!(heard.recv().unwrap(), "after it ran");
    thread::sleep(Duration::from_millis(50));
    drop(after);
    println!("detached: one while it ran, one after");
    2
}

fn main() {
    let marked = contended_mutex() + condvar_ping_pong() + readers_and_a_writer() + once();
    timed_wait();
    let marked = marked + deep_stacks() + detached();
    for _ in 0..200 {
        if DROPPED.load(Ordering::SeqCst) == marked {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(DROPPED.load(Ordering::SeqCst), marked, "a thread-local not dropped at its thread's end");
    println!("thread-locals: {marked} dropped at their threads' ends");
    match thread::available_parallelism() {
        Ok(cpus) => println!("cpus {cpus}"),
        Err(e) => println!("cpus unknown: {e}"),
    }
}
