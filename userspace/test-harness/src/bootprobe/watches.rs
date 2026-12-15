//! **A watch's `Ready`s on boot-probe's own queue**: 80 past its 64 behind a drop, none once drained
//! and watched again, none after a close or send, a second refused, and a timer's at its deadline.

use super::words::{verdict_line, within};
use super::*;
use libos::{ErrorKind, Notice, Notify, Timer, watch};

/// The keys of each `Ready` on `q`, and the count of a drop, every other record passed over.
fn heard(q: &Handle<Notify, Only>) -> (Vec<u64>, u32) {
    let (mut keys, mut dropped) = (Vec::new(), 0);
    while let Ok(Some(n)) = q.recv() {
        match Notice::of(&n) {
            Notice::Ready(key) => keys.push(key),
            Notice::Dropped(count) => dropped += count,
            _ => {}
        }
    }
    (keys, dropped)
}

type End = Handle<Channel, Only>;

fn pair() -> Result<(End, End), &'static [u8]> {
    Handle::pair(1).map_err(|_| b"a channel".as_slice())
}

fn ring(end: &Handle<Channel, Only>) -> Result<(), &'static [u8]> {
    end.send(&Msg::new(), &mut Carried::new()).map_err(|_| b"a send".as_slice())
}

fn watched(h: &Handle<Channel, Only>, key: u64) -> Result<(), &'static [u8]> {
    watch(h, key).map_err(|_| b"a watch refused".as_slice())
}

/// **The watch whose handle left posts nothing** when `theirs` rings the object, which a wait on
/// `live`, the object's other handle, shows signalled; and a watch through `live` posts `key` alone.
fn gone(
    q: &Handle<Notify, Only>,
    live: &Handle<Channel, Only>,
    theirs: &Handle<Channel, Only>,
    key: u64,
    why: &'static [u8],
) -> Result<(), &'static [u8]> {
    ring(theirs)?;
    let mut set = WaitSet::<1>::new();
    let _ = set.add(live);
    if !set.wait(within(2_000)).is_ok_and(|s| s.contains(0)) {
        return Err(b"the ring never came");
    }
    let before = heard(q);
    watched(live, key)?;
    if before != (Vec::new(), 0) || heard(q) != (alloc::vec![key], 0) { Err(why) } else { Ok(()) }
}

/// Each step, its first failure said.
fn steps(q: &Handle<Notify, Only>) -> Result<(), &'static [u8]> {
    let mut pairs = Vec::new();
    for key in 0..80 {
        let (ours, theirs) = pair()?;
        ring(&theirs)?;
        watched(&ours, key)?;
        pairs.push((ours, theirs));
    }
    let (mut keys, dropped) = heard(q);
    keys.sort_unstable();
    keys.dedup();
    if dropped != 16 || keys.len() != 64 || keys.iter().any(|&k| k >= 80) {
        return Err(b"not 64 Readys, each a key of its own, behind a drop of 16");
    }
    for (key, (ours, _)) in (0..).zip(&pairs) {
        let _ = ours.recv(&mut Msg::new());
        watched(ours, key)?;
    }
    if heard(q) != (Vec::new(), 0) {
        return Err(b"a channel drained and watched again posted");
    }
    let (closed, theirs) = pair()?;
    let other = closed.duplicate(Rights::RECV | Rights::WAIT).map_err(|_| b"a duplicate".as_slice())?;
    watched(&closed, 100)?;
    if !watch(&other, 102).is_err_and(|e| e.kind() == ErrorKind::AlreadyExists) {
        return Err(b"a watch through another handle took one standing unspent");
    }
    drop(closed);
    gone(q, &other, &theirs, 101, b"a watch on a closed handle posted, or the live one did not")?;
    let ((sent, theirs), (carrier, far)) = (pair()?, pair()?);
    watched(&sent, 200)?;
    let mut carried = Carried::new();
    let _ = carried.push(sent);
    carrier.send(&Msg::new(), &mut carried).map_err(|_| b"a handle's send".as_slice())?;
    let mut arrived = far.recv(&mut Msg::new()).map_err(|_| b"a handle's receive".as_slice())?;
    let back: Handle<Channel, Only> = arrived.take(0).ok_or(b"no handle came".as_slice())?;
    gone(q, &back, &theirs, 201, b"a watch on a sent handle posted, or the received one's did not")?;
    let timer = Handle::<Timer, Only>::create().map_err(|_| b"a timer".as_slice())?;
    timer.set(time::now().unwrap_or(0) + 10_000_000).map_err(|_| b"a timer's set".as_slice())?;
    watch(&timer, 300).map_err(|_| b"a timer's watch refused".as_slice())?;
    let mut set = WaitSet::<1>::new();
    let _ = set.add(q);
    let _ = set.wait(within(2_000));
    if heard(q) != (alloc::vec![300], 0) {
        return Err(b"no Ready at the timer's deadline");
    }
    Ok(())
}

/// **What a watch posts**, run with no child of boot-probe's alive, whose `ChildExited` a drop in its
/// queue could take, the queue read empty first.
pub(super) fn watches_test(notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] =
        b"watches: 80 Readys past the queue's 64 behind a drop, none drained, none after a close or a send, a timer's";
    let Some(q) = notify else { return verdict_line(WHAT, Some(b"no notifications")) };
    let _ = heard(q);
    verdict_line(WHAT, steps(q).err())
}
