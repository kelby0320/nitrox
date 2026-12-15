//! The scheduler gate, the CPU count, and the hard-float gate.

use super::*;

/// Find the first occurrence of `key` in `text` and parse the ASCII decimal
/// run that follows it. `None` if the key is absent or not followed by a digit.
fn parse_field(text: &[u8], key: &[u8]) -> Option<u64> {
    let start = text.windows(key.len()).position(|w| w == key)? + key.len();
    let mut n: u64 = 0;
    let mut any = false;
    for &b in &text[start..] {
        if !b.is_ascii_digit() {
            break;
        }
        any = true;
        n = n.wrapping_mul(10).wrapping_add((b - b'0') as u64);
    }
    if any { Some(n) } else { None }
}

/// Count the `cpu=` rows in a `/proc/sched/stats` snapshot whose `switches`
/// counter is nonzero.
fn cpus_with_switches(text: &[u8]) -> u64 {
    let mut n = 0;
    for line in text.split(|&b| b == b'\n') {
        if line.starts_with(b"cpu=") && parse_field(line, b"switches=").is_some_and(|v| v > 0) {
            n += 1;
        }
    }
    n
}

/// The **hardware floating point** verdict gate, checked at the single PASS point like
/// [`sched_gate`]. It proves from ring 3 that `f64` arithmetic and the kernel's FP register
/// swap on context switch work:
///
/// - **Against integer math.** Σ v[k]² is computed in `f64` and again in `u64` and must agree
///   *exactly* (every value is a small exact integer), so a self-consistent-but-wrong FPU (a
///   bad multiply, a stuck rounding mode, an uninitialised `MXCSR`) fails here where a
///   float-only check would not.
/// - **Round trip across a syscall.** `x → 2x+1 → (x-1)/2` is exactly invertible at these
///   magnitudes; the process crosses into the kernel (and may be preempted and migrated)
///   between the halves, and the inverse must reproduce the original bit patterns.
/// - **Scalar vs. AVX2, and `XCR0` from ring 3.** When the CPU has AVX2 *and* the OS
///   enabled the SSE+AVX state components (read back with `XGETBV`, independently confirming
///   the kernel's `XCR0` write), the same sum through `#[target_feature(enable = "avx2")]`
///   intrinsics must match exactly.
///
/// **Why beside the verdict and not in the demo `parent`.** Whoever owns the verdict races
/// the demo chain: on a fast boot the run was adjudicated PASS while the FP workers were still
/// running, so the check silently did not execute. Running it immediately before the only
/// `SYS_TEST_EXIT(PASS)` call is what makes it airtight.
pub(super) fn fp_gate() -> bool {
    const LANES: usize = 8;
    let mut v = [0f64; LANES];
    let mut expect_sq: u64 = 0;
    #[allow(clippy::needless_range_loop, reason = "the index also feeds arithmetic or a second array")]
    for k in 0..LANES {
        let n = 1024 + k as u64;
        v[k] = n as f64;
        expect_sq += n * n;
    }
    let original = v;

    let sum_scalar = |a: &[f64; LANES]| {
        let mut acc = 0.0f64;
        for x in a.iter() {
            acc += x * x;
        }
        acc
    };

    if sum_scalar(&v) != expect_sq as f64 {
        log::write(b"boot-probe: fp gate FAIL (f64 disagrees with integer math)\n");
        return false;
    }

    for x in v.iter_mut() {
        *x = *x * 2.0 + 1.0;
    }
    log::write(b"");
    for x in v.iter_mut() {
        *x = (*x - 1.0) / 2.0;
    }
    if v != original || sum_scalar(&v) != expect_sq as f64 {
        log::write(b"boot-probe: fp gate FAIL (state lost across a syscall)\n");
        return false;
    }

    match fp_avx2_usable() {
        Err(()) => {
            log::write(b"boot-probe: fp gate FAIL (CPU has AVX2 but XCR0 lacks YMM state)\n");
            false
        }
        Ok(false) => {
            log::write(b"boot-probe: fp gate ok (f64 verified in ring 3; no AVX2)\n");
            true
        }
        Ok(true) => {
            // SAFETY: `fp_avx2_usable` confirmed the CPU feature and that the OS enabled
            // the SSE+AVX state components in `XCR0`.
            let simd = unsafe { fp_sum_squares_avx2(&v) };
            if simd != expect_sq as f64 {
                log::write(b"boot-probe: fp gate FAIL (avx2 disagrees with scalar)\n");
                return false;
            }
            log::write(b"boot-probe: fp gate ok (f64 + avx2 verified in ring 3)\n");
            true
        }
    }
}

/// `CPUID`, unprivileged at CPL 3. Returns `(eax, ebx, ecx, edx)`.
fn fp_cpuid(leaf: u32, subleaf: u32) -> (u32, u32, u32, u32) {
    let (a, b, c, d);
    // SAFETY: `cpuid` has no memory effects and is valid in ring 3. `rbx` is reserved by
    // LLVM, so it is routed through `rsi` by hand.
    unsafe {
        core::arch::asm!(
            "mov rsi, rbx",
            "cpuid",
            "xchg rsi, rbx",
            inlateout("eax") leaf => a,
            lateout("esi") b,
            inlateout("ecx") subleaf => c,
            lateout("edx") d,
            options(nostack, preserves_flags),
        );
    }
    (a, b, c, d)
}

/// `Ok(true)` if AVX2 is usable from this process, `Ok(false)` if the CPU or OS simply
/// does not offer it, `Err(())` if the CPU has AVX2 but the OS left the `YMM` state
/// component disabled — a kernel bug worth failing on rather than silently degrading.
fn fp_avx2_usable() -> Result<bool, ()> {
    let (_, _, ecx1, _) = fp_cpuid(1, 0);
    let osxsave = ecx1 & (1 << 27) != 0;
    let (_, ebx7, _, _) = fp_cpuid(7, 0);
    let cpu_has_avx2 = ebx7 & (1 << 5) != 0;
    if !osxsave {
        return Ok(false);
    }
    let (lo, hi): (u32, u32);
    // SAFETY: `CR4.OSXSAVE` confirmed above, so `XGETBV` is not `#UD`; ECX=0 selects
    // `XCR0`, the only extended control register that exists.
    unsafe {
        core::arch::asm!("xgetbv", in("ecx") 0u32, out("eax") lo, out("edx") hi,
                         options(nomem, nostack, preserves_flags));
    }
    let xcr0 = ((hi as u64) << 32) | (lo as u64);
    let ymm_enabled = xcr0 & 0b110 == 0b110; // SSE (bit 1) + AVX (bit 2)
    if cpu_has_avx2 && !ymm_enabled {
        return Err(());
    }
    Ok(cpu_has_avx2 && ymm_enabled)
}

/// Σ v[k]² through AVX2, four `f64` lanes at a time.
///
/// # Safety
/// The caller must have confirmed AVX2 is usable via [`fp_avx2_usable`].
#[target_feature(enable = "avx2")]
unsafe fn fp_sum_squares_avx2(v: &[f64; 8]) -> f64 {
    use core::arch::x86_64::*;
    // SAFETY: `v` is 8 contiguous `f64`, so both 4-lane loads stay in bounds; the caller
    // confirmed the AVX2 feature is present.
    unsafe {
        let a = _mm256_loadu_pd(v.as_ptr());
        let b = _mm256_loadu_pd(v.as_ptr().add(4));
        let acc = _mm256_add_pd(_mm256_mul_pd(a, a), _mm256_mul_pd(b, b));
        // The lane values are exact integers well under 2^53, so addition is exact and
        // this reassociation is bit-identical to the scalar left-to-right sum.
        let hi = _mm256_extractf128_pd(acc, 1);
        let lo = _mm256_castpd256_pd128(acc);
        let s = _mm_add_pd(lo, hi);
        let s = _mm_add_sd(s, _mm_unpackhi_pd(s, s));
        _mm_cvtsd_f64(s)
    }
}

/// **The CPU count a program reads is the machine's**: `/proc/cpus`, read through libos as `std`
/// will read it, is at least one and at most `/proc/sched/stats`' `cpus_online=`, which also counts
/// a CPU parked for good, as the online set does not.
pub(super) fn cpu_count_test(root: Root<'_>) -> bool {
    let online = lookup::<File, MapRead, _>(root, "/proc/sched/stats", Rights::MAP_READ).ok().and_then(|stats| {
        let mut text = [0u8; 4096];
        stats.map(4096).ok()?.read_into(0, &mut text).ok()?;
        parse_field(&text, b"cpus_online=")
    });
    let read = libos::system::cpus(root).map(|n| n.get() as u64);
    let mut line = Line::new();
    line.s(b"boot-probe: /proc/cpus reads ").u(read.unwrap_or(0)).s(b", and ").u(online.unwrap_or(0));
    line.s(b" CPUs are online");
    let ok = matches!((read, online), (Ok(read), Some(online)) if read <= online);
    line.s(if ok { b" ok" } else { b" FAIL" }).end();
    ok
}

/// **What memory the machine has, and boot-probe's own, at the end of its run**: `/proc/memory`
/// and `/proc/self/status`, said for the gates' sizes to be weighed against; judged only to be
/// some, and each part of its whole.
pub(super) fn memory_line(root: Root<'_>) -> bool {
    let field = |path: &str, key: &[u8]| {
        let file = lookup::<File, MapRead, _>(root, path, Rights::MAP_READ).ok()?;
        let mut text = [0u8; 256];
        file.map(4096).ok()?.read_into(0, &mut text).ok()?;
        parse_field(&text, key)
    };
    let (total, free) = (field("/proc/memory", b"total=").unwrap_or(0), field("/proc/memory", b"free=").unwrap_or(0));
    let (held, peak) =
        (field("/proc/self/status", b"resident=").unwrap_or(0), field("/proc/self/status", b"peak=").unwrap_or(0));
    let ok = 0 < free && free < total && 0 < held && held <= peak;
    let mut line = Line::new();
    line.s(b"boot-probe: memory: ").u(total >> 20).s(b" MiB, ").u(free >> 20).s(b" MiB free; boot-probe holds ");
    line.u(held >> 10).s(b" KiB, at most ").u(peak >> 10).s(if ok { b" KiB ok" } else { b" KiB FAIL" }).end();
    ok
}

/// The scheduler verdict gate, checked at the single PASS point: resolve `/proc/sched/stats`
/// through the inherited namespace, map the snapshot, and require **at least two CPUs with
/// nonzero `switches`**. Login proving alone must not PASS a boot whose SMP substrate has died,
/// and running before the only `SYS_TEST_EXIT(PASS)` call means a failure cannot lose a race to
/// the verdict.
pub(super) fn sched_gate(root: Root<'_>) -> bool {
    let Ok(stats) = lookup::<File, MapRead, _>(root, "/proc/sched/stats", Rights::MAP_READ) else {
        log::write(b"boot-probe: sched gate: lookup FAIL\n");
        return false;
    };
    let Ok(mapped) = stats.map(4096) else {
        log::write(b"boot-probe: sched gate: map FAIL\n");
        return false;
    };
    // A page the kernel mapped MAP_READ holding the snapshot text (zero-padded to the page).
    let mut text = [0u8; 4096];
    let active = match mapped.read_into(0, &mut text) {
        Ok(()) => cpus_with_switches(&text),
        Err(_) => 0,
    };
    drop(mapped);
    drop(stats);
    if active >= 2 {
        log::write(b"boot-probe: sched gate ok (>=2 CPUs with switches>0)\n");
        true
    } else {
        log::write(b"boot-probe: sched gate FAIL (<2 CPUs with switches>0)\n");
        false
    }
}
