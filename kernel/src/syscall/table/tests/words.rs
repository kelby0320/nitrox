//! `sys_wait` on a word, and `sys_wake`: what each refuses, and what a word that differs answers.

use super::*;
use crate::arch::user_access::FAIL_LOADS;
use crate::libkern::io_result::WAIT_WORD;
use crate::mm::vmm::Vma;
use crate::object::Thread;
use crate::object::file_object::Producer;
use crate::object::thread::test_support::user_thread_no_stack;
use core::sync::atomic::AtomicU32;

const END: u64 = USER_VIRT_END;

fn as_a_thread<R>(f: impl FnOnce() -> R) -> R {
    init_global_heap();
    crate::handle::global::init_for_tests();
    crate::sched::with_current(Ref::new(Thread::try_new(0, 0).unwrap()), f)
}

fn wait(deadline: u64, word: u64, expected: u64) -> isize {
    dispatch(SYS_WAIT, 0, 0, 0, deadline, word, expected)
}

#[test]
fn a_wait_refuses_a_word_it_cannot_read_whole() {
    as_a_thread(|| {
        let w = AtomicU32::new(5);
        let at = w.as_ptr() as u64;
        for misaligned in 1..4 {
            assert_eq!(wait(u64::MAX, at + misaligned, 5), KError::InvalidArgument.as_isize());
        }
        for past in [END, END + 4, !3] {
            assert_eq!(wait(u64::MAX, past, 5), KError::FaultFromUser.as_isize(), "{past:#x}");
        }
        assert_eq!(wait(u64::MAX, at, 1 << 32), KError::InvalidArgument.as_isize(), "no `u32`");
        assert_eq!(wait(u64::MAX, 0, 5), KError::InvalidArgument.as_isize(), "no word to hold it");
        assert_eq!(wait(u64::MAX, 0, 0), KError::InvalidArgument.as_isize(), "a wait for ever on nothing");
        assert_eq!(wait(0, at, 5), KError::WouldBlock.as_isize(), "a poll that finds nothing");
    });
}

/// **A word that differs ends the wait at once, saying so beside the count**, of handles or none.
#[test]
fn a_word_that_differs_ends_the_wait_at_once() {
    as_a_thread(|| {
        let w = AtomicU32::new(u32::MAX);
        let at = w.as_ptr() as u64;
        for deadline in [0, 1, u64::MAX] {
            assert_eq!(wait(deadline, at, 5), WAIT_WORD as isize);
        }
        assert_eq!(wait(0, at, u64::from(u32::MAX)), KError::WouldBlock.as_isize());
        for near in [0xFFFF, 0xFFFF_0000, 0x7FFF_FFFF, 0xFFFF_FFFE] {
            assert_eq!(wait(0, at, near), WAIT_WORD as isize, "all 32 bits compared, {near:#x}");
        }
        // On no handles the arrays are not looked at.
        assert_eq!(dispatch(SYS_WAIT, u64::MAX, 0, u64::MAX, u64::MAX, at, 5), WAIT_WORD as isize);

        // Signaled: the host's clock reads 0, so no timer is ever due.
        let po = Ref::new(PendingOperation::try_new().unwrap());
        crate::sched::complete_pending_op(&po, 0, 9);
        let h = install(0, po.erase(), Rights::WAIT).unwrap();
        let mut out = IoResult::ready(0);
        let (handles, results) = (&raw const h as u64, &raw mut out as u64);
        assert_eq!(dispatch(SYS_WAIT, handles, 1, results, u64::MAX, at, 5), WAIT_WORD as isize | 1);
        assert_eq!(out, IoResult::completed_with_result(h.bits(), 0, 9), "and the handle's result");
        let alone = dispatch(SYS_WAIT, handles, 1, results, u64::MAX, at, u64::from(u32::MAX));
        assert_eq!(alone, 1, "a handle alone");
        assert_eq!(dispatch(SYS_WAIT, handles, 1, results, 0, 0, 0), 1, "with no word");
        let none = dispatch(SYS_WAIT, handles, 1, results, 0, 0, 5);
        assert_eq!(none, KError::InvalidArgument.as_isize(), "a value with no word to hold it");
        drop(crate::handle::global::get().close(h, 0).unwrap());
    });
}

/// **A word not present is paged in and looked at again; one nothing pages in is a fault**, and not
/// a wait, nor tried for ever.
#[test]
fn a_word_not_present_is_paged_in_or_a_fault() {
    init_global_heap();
    let w = AtomicU32::new(7);
    let at = w.as_ptr() as u64;
    let process = process_mapping(at, None);
    let th = || Ref::new(user_thread_no_stack(1, process.clone(), 0x1000, 0x2000));
    crate::sched::with_current(th(), || {
        FAIL_LOADS.with(|f| f.set(2));
        assert_eq!(wait(u64::MAX, at, 5), WAIT_WORD as isize, "read the third time");
        assert_eq!(FAIL_LOADS.with(|f| f.get()), 0);
    });
    assert!(process.address_space().unwrap().translate(VirtAddr::new(at)).is_some(), "paged in");
    let elsewhere = at + 4 * PAGE_SIZE as u64;
    for (word, thread) in [(elsewhere, th()), (at, Ref::new(Thread::try_new(0, 0).unwrap()))] {
        crate::sched::with_current(thread, || {
            FAIL_LOADS.with(|f| f.set(1));
            assert_eq!(wait(u64::MAX, word, 5), KError::FaultFromUser.as_isize(), "{word:#x}");
        });
    }
}

/// **A file's page that only a fill would bring in ends the wait at once**, and nothing waits on its
/// producer, whether it has gone or would park the thread.
#[test]
fn a_word_on_a_file_page_not_resident_ends_the_wait_unread() {
    init_global_heap();
    crate::handle::global::init_for_tests();
    let w = AtomicU32::new(7);
    let at = w.as_ptr() as u64;
    for producer in [Producer::FsServer { reg: gone(), suffix: suffix() }, Producer::Stub { base: 0 }] {
        let process = process_mapping(at, Some(producer));
        crate::sched::with_current(Ref::new(user_thread_no_stack(1, process.clone(), 0x1000, 0x2000)), || {
            for deadline in [0, 1_000, u64::MAX] {
                FAIL_LOADS.with(|f| f.set(1));
                assert_eq!(wait(deadline, at, 7), WAIT_WORD as isize, "deadline {deadline}");
            }
            let po = Ref::new(PendingOperation::try_new().unwrap());
            crate::sched::complete_pending_op(&po, 0, 9);
            let h = install(7, po.erase(), Rights::WAIT).unwrap();
            let mut out = IoResult::ready(0);
            FAIL_LOADS.with(|f| f.set(1));
            let both = dispatch(SYS_WAIT, &raw const h as u64, 1, &raw mut out as u64, 0, at, 7);
            assert_eq!(both, WAIT_WORD as isize | 1);
            assert_eq!(out, IoResult::completed_with_result(h.bits(), 0, 9));
            drop(crate::handle::global::get().close(h, 7).unwrap());
        });
        assert!(process.address_space().unwrap().translate(VirtAddr::new(at)).is_none(), "nothing filled");
    }
}

/// A process with the page of `at` mapped: anonymous memory, or a file of `producer`'s.
fn process_mapping(at: u64, producer: Option<Producer>) -> Ref<Process> {
    let page = |n: u64| VirtAddr::new(n & !(PAGE_SIZE as u64 - 1));
    let asp = AddressSpace::new().unwrap();
    let range = VAddrRange::new(page(at), page(at + PAGE_SIZE as u64)).unwrap();
    match producer {
        None => asp.map_vma_lazy(KBox::try_new(Vma::new(range, Protection::USER)).unwrap()).unwrap(),
        Some(p) => {
            let file = Ref::new(FileObject::try_new(PAGE_SIZE, p).unwrap());
            assert!(asp.map_file(range, Protection::USER, file, 0).is_ok());
        }
    }
    Ref::new(Process::try_new_user(7, asp, crate::libkern::SysCaps::empty()).unwrap())
}

/// **A wake counted for a thread is reported**, though the handles signaled beside it cannot be.
#[test]
fn a_wake_is_reported_when_the_results_cannot_be_written() {
    as_a_thread(|| {
        let w = AtomicU32::new(1);
        let po = Ref::new(PendingOperation::try_new().unwrap());
        crate::sched::complete_pending_op(&po, 0, 9);
        let h = install(0, po.erase(), Rights::WAIT).unwrap();
        let unwritable =
            |expected| dispatch(SYS_WAIT, &raw const h as u64, 1, END - 8, u64::MAX, w.as_ptr() as u64, expected);
        assert_eq!(unwritable(5), WAIT_WORD as isize, "the word's end");
        assert_eq!(unwritable(1), KError::FaultFromUser.as_isize(), "a handle's alone");
        drop(crate::handle::global::get().close(h, 0).unwrap());
    });
}

/// A registration whose server has gone, which starts no fill.
fn gone() -> Ref<UserspaceServerReg> {
    let (kernel_end, server_end) = IpcChannel::try_new_pair(2).unwrap();
    let reg = UserspaceServerReg::try_new(kernel_end).unwrap();
    assert!(crate::sched::us_server_attach(&reg).is_none());
    drop(server_end);
    reg
}

fn suffix() -> crate::libkern::KString {
    crate::libkern::KString::new()
}

#[test]
fn a_wake_refuses_a_null_or_misaligned_word_and_reads_none() {
    as_a_thread(|| {
        let wake = |word, count| dispatch(SYS_WAKE, word, count, 0, 0, 0, 0);
        assert_eq!(wake(0, 1), KError::InvalidArgument.as_isize());
        for misaligned in [0x1001, 0x1002, 0x1003] {
            assert_eq!(wake(misaligned, 1), KError::InvalidArgument.as_isize());
        }
        assert_eq!(wake(END, 1), KError::FaultFromUser.as_isize());
        assert_eq!(wake(0x1000, u64::MAX), 0, "nothing is mapped there, and no one waits");
    });
}
