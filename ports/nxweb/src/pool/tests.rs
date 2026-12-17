use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::*;

/// A piece of work that runs until `release`, counting itself in `running`; stopped once `stop`.
fn held(
    running: &Arc<AtomicUsize>,
    most: &Arc<AtomicUsize>,
    release: &Arc<AtomicBool>,
    stop: &Arc<AtomicBool>,
) -> Work {
    let (running, most, release, stop) = (running.clone(), most.clone(), release.clone(), stop.clone());
    Work {
        stopped: Arc::new(move || stop.load(Ordering::SeqCst)),
        run: Box::new(move || {
            most.fetch_max(running.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            while !release.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(2));
            }
            running.fetch_sub(1, Ordering::SeqCst);
        }),
    }
}

fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(5), "{what}: not in five seconds");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn flags() -> (Arc<AtomicUsize>, Arc<AtomicUsize>, Arc<AtomicBool>, Arc<AtomicBool>) {
    (Arc::default(), Arc::default(), Arc::default(), Arc::default())
}

/// **At most `live` pieces run at once**, and each queued runs.
#[test]
fn at_most_live_pieces_run_at_once() {
    let pool = Pool::new(3, 10);
    let (running, most, release, stop) = flags();
    for _ in 0..8 {
        pool.push(held(&running, &most, &release, &stop));
    }
    until("three running", || running.load(Ordering::SeqCst) == 3);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!((most.load(Ordering::SeqCst), pool.threads()), (3, 3));
    release.store(true, Ordering::SeqCst);
    until("all run", || running.load(Ordering::SeqCst) == 0 && pool.lock().waiting.is_empty());
}

/// **A thread held by stopped work no longer counts**: what waits runs on a thread started in its
/// place, `stuck_max` threads more at most; and once the stopped work ends, the pool is `live`
/// threads again.
#[test]
fn a_thread_held_by_stopped_work_is_replaced_up_to_a_bound() {
    let pool = Pool::new(1, 2);
    let (running, most, release, _) = flags();
    for n in 1..=3 {
        let stop = Arc::new(AtomicBool::new(false));
        pool.push(held(&running, &most, &release, &stop));
        until("it runs", || running.load(Ordering::SeqCst) == n);
        stop.store(true, Ordering::SeqCst);
    }
    let (late, _, freed, never) = flags();
    pool.push(held(&late, &most, &freed, &never));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!((late.load(Ordering::SeqCst), pool.threads()), (0, 3), "past the bound, work waits");
    release.store(true, Ordering::SeqCst);
    freed.store(true, Ordering::SeqCst);
    until("the waiting work ran", || pool.lock().waiting.is_empty() && running.load(Ordering::SeqCst) == 0);
    until("one thread again", || pool.threads() == 1);
}
