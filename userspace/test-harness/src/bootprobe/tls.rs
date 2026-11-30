//! Each thread's TLS base is its own, whatever its CPU ran before it.

use super::*;

/// `test-stage`'s TLS children, by `arg0`, and the words of the page they share.
const TLS_OWN: u64 = 0x544c_0001;
const TLS_LOADER: u64 = 0x544c_0002;
const TLS_SPINNER: u64 = 0x544c_0003;
const TLS_NO_INSTRUCTION: u64 = 0x544c_0004;
const WORD_DONE: usize = 0;
const WORD_WRONG: usize = 1;
const WORD_FIRST_WRONG: usize = 2;
const WORD_ZEROED: usize = 4;
const WORD_RAN: usize = 5;

/// Run one `test-stage` child per kind, sharing a page, until all have exited: the page's words.
fn tls_words(root: Root<'_>, kinds: &[u64]) -> Result<[u64; 6], &'static [u8]> {
    let (mem, page) = shared_page().ok_or(b"no page".as_slice())?;
    let mut children = Vec::new();
    for &kind in kinds {
        let (mine, its) = channel().ok_or(b"no channel".as_slice())?;
        if !spawn_stage(root, kind, Some(&mem), its) {
            return Err(b"no child");
        }
        children.push(mine);
    }
    let deadline = clock_ns() + 10_000 * MS;
    if !children.iter().all(|mine| peer_gone_by(mine, deadline)) {
        return Err(b"a child had not exited in 10 s");
    }
    let mut words = [0u64; 6];
    for (i, word) in words.iter_mut().enumerate() {
        let mut bytes = [0u8; 8];
        page.read_into(8 * i, &mut bytes).map_err(|_| b"the page cannot be read".as_slice())?;
        *word = u64::from_le_bytes(bytes);
    }
    Ok(words)
}

/// Print `what`'s verdict: every read of a base gave the thread's own, and `met` besides.
fn tls_verdict(what: &[u8], words: Result<[u64; 6], &'static [u8]>, met: impl Fn(&[u64; 6]) -> bool) -> bool {
    let mut line = Line::new();
    line.s(b"boot-probe: ").s(what);
    match words {
        Ok(w) if w[WORD_WRONG] != 0 => line
            .s(b" FAIL: ")
            .u(w[WORD_WRONG])
            .s(b" reads of another base, first of ")
            .u(w[WORD_FIRST_WRONG] & 0xFFFF_FFFF)
            .s(b" where ")
            .u(w[WORD_FIRST_WRONG] >> 32)
            .s(b" was set")
            .end(),
        Ok(w) if !met(&w) => {
            line.s(b" FAIL: done ").u(w[WORD_DONE]).s(b" zeroed ").u(w[WORD_ZEROED]).s(b" ran ").u(w[WORD_RAN]).end()
        }
        Ok(_) => {
            line.s(b" ok").end();
            return true;
        }
        Err(why) => line.s(b" FAIL: ").s(why).end(),
    }
    false
}

/// **Two CPUs' threads each read their own base through `fs:`**, across ticks, sleeps and moves
/// between the CPUs, and one that has set none reads 0's.
pub(super) fn each_thread_keeps_its_tls_base_test(root: Root<'_>) -> bool {
    let words = tls_words(root, &[TLS_OWN]);
    tls_verdict(b"each thread keeps its own TLS base across switches and interrupts", words, |w| w[WORD_DONE] == 6)
}

/// **A thread that loads `FS` itself changes no other's base**: a thread of another process, switched
/// to straight after it on one CPU, reads its own, though the two are equal.
pub(super) fn a_thread_that_loads_the_tls_segment_changes_no_other_test(root: Root<'_>) -> bool {
    let words = tls_words(root, &[TLS_SPINNER, TLS_LOADER]);
    let zeroed = |w: &[u64; 6]| w[WORD_DONE] == 1 && w[WORD_ZEROED] > 0;
    tls_verdict(b"a thread that loads the TLS segment changes no other thread's base", words, zeroed)
}

/// **Ring 3 sets a base by the call alone**: the instructions that would also set `GS_BASE`, which
/// the syscall entry rests on, are off, and one faults its thread.
pub(super) fn tls_is_set_by_the_call_alone_test(root: Root<'_>) -> bool {
    let words = tls_words(root, &[TLS_NO_INSTRUCTION]);
    tls_verdict(b"ring 3 has no segment-base instructions", words, |w| w[WORD_DONE] == 1 && w[WORD_RAN] == 0)
}
