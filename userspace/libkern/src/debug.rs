//! Debug output helpers: `kprint`, `exit`, and no-alloc integer formatters.

use crate::syscall::{SYS_DEBUG_KPRINT, syscall4};

/// Write `msg` to the kernel serial log (`sys_kprint`).
///
/// **Atomic per call and nothing more.** A line assembled from several `kprint`s can be
/// split down the middle by any other process logging in between.
/// TODO(atomic-log-lines): `docs/rationale/deferred-decisions.md`.
pub fn kprint(msg: &[u8]) {
    // SAFETY: passes a valid (ptr, len) pair the kernel copies from; no handles.
    unsafe {
        syscall4(SYS_DEBUG_KPRINT, msg.as_ptr() as u64, msg.len() as u64, 0, 0);
    }
}

/// Terminate the calling process with `status`, a normal end. Diverges (never returns). Each exit
/// issues its own syscall, as `check-syscalls` finds a wrapper by the call in its body.
#[cfg(all(not(miri), target_arch = "x86_64"))]
pub fn exit(status: i64) -> ! {
    // SAFETY: `sys_process_exit` diverges for `EXIT_NORMAL`; control never returns, so
    // `options(noreturn)` is sound.
    unsafe {
        core::arch::asm!(
            "syscall",
            in("rax") crate::syscall::SYS_PROCESS_EXIT,
            in("rdi") status,
            in("rsi") crate::abi::EXIT_NORMAL as u64,
            options(noreturn, nostack),
        );
    }
}

/// Terminate the calling process as crashed, with `code`: an exception's kind, or
/// [`CRASH_ABORTED`](crate::abi::CRASH_ABORTED) for an abort. Diverges (never returns).
#[cfg(all(not(miri), target_arch = "x86_64"))]
pub fn crash(code: i32) -> ! {
    // SAFETY: `sys_process_exit` diverges for `EXIT_CRASHED`; control never returns, so
    // `options(noreturn)` is sound.
    unsafe {
        core::arch::asm!(
            "syscall",
            in("rax") crate::syscall::SYS_PROCESS_EXIT,
            in("rdi") code as i64,
            in("rsi") crate::abi::EXIT_CRASHED as u64,
            options(noreturn, nostack),
        );
    }
}

/// [`exit`] without the instruction, as [`crate::syscall::syscall6`]'s twin is: its test fails.
#[cfg(any(miri, not(target_arch = "x86_64")))]
pub fn exit(status: i64) -> ! {
    panic!("exit({status})")
}

/// [`crash`] without the instruction, as [`exit`] is.
#[cfg(any(miri, not(target_arch = "x86_64")))]
pub fn crash(code: i32) -> ! {
    panic!("crash({code})")
}

/// End the calling thread with `status`; the process goes on while another of its threads does.
/// Diverges (never returns).
#[cfg(all(not(miri), target_arch = "x86_64"))]
pub fn thread_exit(status: i64) -> ! {
    // SAFETY: `sys_thread_exit` never returns to the thread that makes it, so `options(noreturn)`
    // is sound.
    unsafe {
        core::arch::asm!(
            "syscall",
            in("rax") crate::syscall::SYS_THREAD_EXIT,
            in("rdi") status,
            options(noreturn, nostack),
        );
    }
}

/// [`thread_exit`] without the instruction, as [`exit`] is.
#[cfg(any(miri, not(target_arch = "x86_64")))]
pub fn thread_exit(status: i64) -> ! {
    panic!("thread_exit({status})")
}

/// End the calling thread with `status`, the `len` bytes mapped at `addr` unmapped first, which may
/// be the thread's own stack: nothing between the two calls touches memory. An unmap the kernel
/// refuses leaves the mapping, and the thread ends all the same. Diverges (never returns).
/// # Safety
/// Nothing in the process uses that mapping once this is called, the calling thread included.
#[cfg(all(not(miri), target_arch = "x86_64"))]
pub unsafe fn thread_exit_unmapping(addr: u64, len: u64, status: i64) -> ! {
    // SAFETY: the unmap is this fn's contract; `rdx` survives a `syscall`, and `sys_thread_exit`
    // never returns, so `options(noreturn)` is sound.
    unsafe {
        core::arch::asm!(
            "syscall",
            "mov eax, {exit}",
            "mov rdi, rdx",
            "syscall",
            exit = const crate::syscall::SYS_THREAD_EXIT,
            in("rax") crate::syscall::SYS_MEMORY_UNMAP,
            in("rdi") addr,
            in("rsi") len,
            in("rdx") status,
            options(noreturn, nostack),
        );
    }
}

/// [`thread_exit_unmapping`] without the instruction, as [`exit`] is.
/// # Safety
/// None of its own: nothing is unmapped, as nothing is mapped.
#[cfg(any(miri, not(target_arch = "x86_64")))]
pub unsafe fn thread_exit_unmapping(_addr: u64, _len: u64, status: i64) -> ! {
    panic!("thread_exit({status})")
}

/// Format `v` as decimal into `buf`, returning the written suffix. No alloc.
pub fn fmt_u64(mut v: u64, buf: &mut [u8; 20]) -> &[u8] {
    if v == 0 {
        buf[0] = b'0';
        return &buf[..1];
    }
    let mut i = buf.len();
    while v > 0 {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    &buf[i..]
}

/// Format `v` as `0x`-prefixed, 16-digit lowercase hex into `buf`. No alloc.
pub fn fmt_hex(v: u64, buf: &mut [u8; 18]) -> &[u8] {
    buf[0] = b'0';
    buf[1] = b'x';
    let mut i = 0;
    while i < 16 {
        let nib = ((v >> ((15 - i) * 4)) & 0xf) as u8;
        buf[2 + i] = if nib < 10 { b'0' + nib } else { b'a' + (nib - 10) };
        i += 1;
    }
    &buf[..]
}

/// Print a small unsigned decimal (pids/codes) to the kernel log. No alloc.
pub fn kprint_u64(v: u64) {
    let mut buf = [0u8; 20];
    kprint(fmt_u64(v, &mut buf));
}

/// Print a 64-bit value as `0x`-prefixed 16-digit hex to the kernel log. No alloc.
pub fn kprint_hex(v: u64) {
    let mut buf = [0u8; 18];
    kprint(fmt_hex(v, &mut buf));
}

/// How many bytes a [`Line`] can hold, including its newline.
///
/// Stack-allocated, so this is a per-call cost paid by init and the critical path too.
pub const LINE_MAX: usize = 256;

/// A log line assembled in one buffer and emitted with a **single** `kprint`.
///
/// `kprint` is atomic per call and nothing more: the console is shared, so a line built from
/// several calls can be split by any other process that logs in between.
///
/// ```ignore
/// Line::new().s(b"init: reaped pid=").u(pid).s(b" code=").i(code).end();
/// ```
///
/// **A truncated line says so**, with a trailing `...`: the QEMU gates match on these lines.
pub struct Line {
    buf: [u8; LINE_MAX],
    len: usize,
    overflowed: bool,
}

impl Default for Line {
    /// Delegates to [`Line::new`].
    fn default() -> Self {
        Self::new()
    }
}

impl Line {
    /// An empty line.
    pub fn new() -> Self {
        Self { buf: [0; LINE_MAX], len: 0, overflowed: false }
    }

    /// Append raw bytes.
    pub fn s(&mut self, b: &[u8]) -> &mut Self {
        for &c in b {
            // One byte is always held back for the newline, so `finish` cannot be the thing
            // that overflows and a line always terminates.
            if self.len < LINE_MAX - 1 {
                self.buf[self.len] = c;
                self.len += 1;
            } else {
                self.overflowed = true;
            }
        }
        self
    }

    /// Append bytes that came from somewhere else — a wire record, a filename, a client.
    ///
    /// **A console line is a claim about who said it, and the gates believe it.** They match on
    /// exact console lines, so a newline in a client's string or a filename ends the server's
    /// line and starts one that appears to have come from the server.
    ///
    /// For text that crossed a trust boundary, not for strings the image itself carries.
    ///
    /// Every byte below `0x20`, plus `0x7F`, becomes `?`. Not dropped — a name that is entirely
    /// control characters would otherwise print as nothing at all, which reads as a missing
    /// field rather than a strange one. Multi-byte UTF-8 passes through untouched: its
    /// continuation bytes are all `0x80` and above, so nothing here can cut a character.
    pub fn untrusted(&mut self, b: &[u8]) -> &mut Self {
        for &c in b {
            let c = if c < 0x20 || c == 0x7F { b'?' } else { c };
            self.s(&[c]);
        }
        self
    }

    /// Append an unsigned decimal.
    pub fn u(&mut self, v: u64) -> &mut Self {
        let mut digits = [0u8; 20];
        let d = fmt_u64(v, &mut digits);
        let mut tmp = [0u8; 20];
        let n = d.len();
        tmp[..n].copy_from_slice(d);
        self.s(&tmp[..n])
    }

    /// Append a signed decimal.
    pub fn i(&mut self, v: i64) -> &mut Self {
        if v < 0 {
            self.s(b"-");
            // `unsigned_abs`, not `-v`: negating `i64::MIN` overflows.
            self.u(v.unsigned_abs())
        } else {
            self.u(v as u64)
        }
    }

    /// Append a `0x`-prefixed 16-digit hex value.
    pub fn x(&mut self, v: u64) -> &mut Self {
        let mut buf = [0u8; 18];
        let mut tmp = [0u8; 18];
        tmp.copy_from_slice(fmt_hex(v, &mut buf));
        self.s(&tmp)
    }

    /// Terminate the line and return its bytes, newline included.
    pub fn finish(&mut self) -> &[u8] {
        if self.overflowed {
            // Overwrite the tail rather than append: there is no room to append.
            let cut = self.len.saturating_sub(3);
            self.buf[cut..self.len].copy_from_slice(b"...");
        }
        self.buf[self.len] = b'\n';
        &self.buf[..self.len + 1]
    }

    /// Terminate the line and emit it with one `kprint`.
    pub fn end(&mut self) {
        kprint(self.finish());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(miri)]
    #[test]
    fn under_miri_a_syscall_is_refused() {
        assert_eq!(crate::channel_create(1), Err(crate::error::KError::Unsupported));
    }

    #[cfg(miri)]
    #[test]
    #[should_panic(expected = "exit(3)")]
    fn under_miri_an_exit_fails_its_own_test() {
        exit(3)
    }

    #[cfg(miri)]
    #[test]
    #[should_panic(expected = "thread_exit(3)")]
    fn under_miri_a_thread_exit_fails_its_own_test() {
        thread_exit(3)
    }

    #[test]
    fn a_line_assembles_in_order_with_one_newline() {
        let mut l = Line::new();
        assert_eq!(l.s(b"init: reaped pid=").u(7).s(b" code=").i(-1).finish(), b"init: reaped pid=7 code=-1\n");
    }

    #[test]
    fn untrusted_bytes_cannot_end_the_line_they_are_in() {
        assert_eq!(
            Line::new().s(b"compositor: drag name ").untrusted(b"x\ncompositor: drop win=2 on=document").finish(),
            b"compositor: drag name x?compositor: drop win=2 on=document\n",
            "one line out, whatever went in"
        );
        assert_eq!(Line::new().untrusted(b"a\rb").finish(), b"a?b\n");
        assert_eq!(Line::new().untrusted(b"a\x7fb").finish(), b"a?b\n", "and DEL");
        assert_eq!(Line::new().untrusted(b"\n\n").finish(), b"??\n");
        assert_eq!(Line::new().untrusted("notes-café.txt".as_bytes()).finish().len(), 16);
        assert_eq!(Line::new().untrusted(b"plain.txt").finish(), b"plain.txt\n");
    }

    #[test]
    fn multi_digit_values_are_not_reversed_or_truncated() {
        assert_eq!(Line::new().u(1234567890).finish(), b"1234567890\n");
        assert_eq!(Line::new().u(u64::MAX).finish(), b"18446744073709551615\n");
        assert_eq!(Line::new().s(b"a=").u(42).s(b" b=").u(7).finish(), b"a=42 b=7\n");
    }

    #[test]
    fn hex_and_zero_and_the_signed_extreme() {
        assert_eq!(Line::new().x(0xdead_beef).finish(), b"0x00000000deadbeef\n");
        assert_eq!(Line::new().u(0).finish(), b"0\n");
        assert_eq!(Line::new().i(i64::MIN).finish(), b"-9223372036854775808\n");
    }

    #[test]
    fn an_overflowing_line_admits_it_rather_than_looking_complete() {
        let mut l = Line::new();
        for _ in 0..LINE_MAX {
            l.s(b"x");
        }
        let out = l.finish();
        assert_eq!(out.len(), LINE_MAX, "one byte was held back for the newline");
        assert_eq!(&out[out.len() - 4..], b"...\n");
    }

    #[test]
    fn a_line_that_exactly_fills_the_buffer_is_not_marked_cut() {
        let mut l = Line::new();
        for _ in 0..LINE_MAX - 1 {
            l.s(b"y");
        }
        let out = l.finish();
        assert_eq!(out.len(), LINE_MAX);
        assert!(!out.ends_with(b"...\n"), "nothing was dropped");
    }

    #[test]
    fn fmt_u64_cases() {
        let mut b = [0u8; 20];
        assert_eq!(fmt_u64(0, &mut b), b"0");
        assert_eq!(fmt_u64(7, &mut b), b"7");
        assert_eq!(fmt_u64(12345, &mut b), b"12345");
        assert_eq!(fmt_u64(u64::MAX, &mut b), b"18446744073709551615");
    }

    #[test]
    fn fmt_hex_cases() {
        let mut b = [0u8; 18];
        assert_eq!(fmt_hex(0, &mut b), b"0x0000000000000000");
        assert_eq!(fmt_hex(0xc0ffee, &mut b), b"0x0000000000c0ffee");
        assert_eq!(fmt_hex(u64::MAX, &mut b), b"0xffffffffffffffff");
    }
}
