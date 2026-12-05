//! The model's clocks and timers.

use super::*;

pub fn clock_read(clock: u64, out: &mut u64) -> i64 {
    with(|m| match clock {
        libkern::CLOCK_MONOTONIC => {
            m.clock += 1_000;
            *out = m.clock;
            0
        }
        libkern::CLOCK_REALTIME => match m.realtime {
            Some(t) => {
                *out = t + m.clock;
                0
            }
            None => e(KError::Unsupported),
        },
        _ => e(KError::InvalidArgument),
    })
}

pub fn timer_create() -> i64 {
    with(|m| m.mint(Object::Timer(0), Rights::WAIT | Rights::DUPLICATE | Rights::INSPECT | Rights::TRANSFER))
}

/// One-shot only, as nothing in libos sets an interval.
pub fn timer_set(timer: u64, at: u64, interval: u64) -> i64 {
    assert_eq!(interval, 0, "a periodic timer the model does not have");
    with(|m| match m.typed(timer, Rights::empty(), KObjectType::Timer) {
        Ok((o, _)) => {
            m.objects[o] = Object::Timer(at);
            0
        }
        Err(r) => r,
    })
}

/// The soonest a set timer among `objs` fires by `deadline`: where an idle wait runs the clock to.
pub(super) fn next_fire(m: &Mock, objs: &[usize], deadline: u64) -> Option<u64> {
    let fires = objs.iter().filter_map(|&o| match m.objects[o] {
        Object::Timer(at) if at != 0 => Some(at),
        _ => None,
    });
    fires.min().filter(|&at| at <= deadline)
}

/// What a wait that lets time pass completes: every I/O that will, and every bounded send held
/// past its deadline, `TimedOut` with its handles closed.
pub(super) fn pass_time(m: &mut Mock) {
    m.clock += 1_000_000;
    let mut timed_out = Vec::new();
    for o in m.objects.iter_mut() {
        match o {
            Object::Po(po) if !po.never => po.ready = true,
            Object::Channel { held, .. } => {
                while let Some(i) = held.iter().position(|(_, _, bounded)| *bounded) {
                    let (_, po, _) = held.remove(i).expect("found");
                    timed_out.push(po);
                }
            }
            _ => {}
        }
    }
    for po in timed_out {
        if let Object::Po(p) = &mut m.objects[po] {
            p.ready = true;
            p.status = KError::TimedOut as i32;
        }
    }
}
