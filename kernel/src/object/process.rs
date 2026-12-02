//! The [`Process`] kernel object.
//!
//! An address space (optional: [`try_new`](Process::try_new) builds none, for a `Process`
//! needed only as a refcounted object), a notification channel for fault notifications
//! (`docs/architecture/notifications.md`), a root namespace and ambient syscaps. See
//! `docs/architecture/overview.md`.

use crate::libkern::{AllocError, ExitStatus, KBox, SysCaps};
use crate::mm::addr_space::{AddressSpace, FaultIn, FilePage};
use crate::mm::vmm::FaultAccess;
use crate::mm::{PhysAddr, VirtAddr};
use crate::object::header::{Header, Ref, Shared, kobject};
use crate::object::{FileObject, NotificationChannel, ObjectRef};
use core::sync::atomic::{AtomicU64, Ordering};

#[cfg(test)]
std::thread_local! {
    /// The syscaps of the last user process this test thread made, so a test can read a spawned
    /// child's without starting it.
    pub(crate) static MADE_WITH: core::cell::Cell<SysCaps> = const { core::cell::Cell::new(SysCaps::empty()) };
}

/// What [`Process::page_in`] came to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PageIn {
    /// The access may be tried again: the page is there, or the mapping moved meanwhile.
    Retry,
    /// A file's page that only a fill would bring in, and the caller may not wait for one.
    Unread,
    /// Nothing pages it in: no mapping, a protection, a fill that failed, or no memory.
    Refused,
}

/// A process kernel object (`#[repr(C)]`, [`KObjectHeader`] first).
#[repr(C)]
pub struct Process {
    header: Header<Self>,
    pid: u32,
    /// Self-check sentinel; a live `Process` always reads [`Process::MAGIC`].
    magic: u64,
    /// Owned: dropped with the `Process` on the last `ObjectRef` release (`dispatch_destroy`),
    /// tearing down the VMAs and freeing the top-level page table.
    address_space: Option<AddressSpace>,
    /// The notification channel the exception path delivers fault notifications to. The channel
    /// does **not** back-reference the `Process`, so there is no refcount cycle.
    notification_channel: Option<Ref<NotificationChannel>>,
    /// The **parent's** notification channel, where `ChildExited` is delivered when this process
    /// exits; `None` for the boot parent. A held reference, so it outlives this child; no cycle.
    parent_notif: Option<Ref<NotificationChannel>>,
    /// This process's **root namespace** (`docs/architecture/namespace-and-resource-servers.md`);
    /// owned, so it outlives the process's handle to it. `None` until attached. No cycle.
    namespace: Option<ObjectRef>,
    /// **Ambient system capabilities** (`docs/architecture/syscaps.md`): granted at spawn
    /// (`child = parent & args.syscaps`, never amplified), **immutable**, checked at the boundary.
    syscaps: SysCaps,
    /// `0` while the process runs; once a thread has asked it to exit, that exit's status, packed
    /// by [`pack`]. Its other threads end themselves, and the last out reports this status.
    ending: AtomicU64,
}

kobject!(Process);
// SAFETY: a `Process` changes once shared only in `ending`, an atomic, and in its address space,
// behind that space's lock: its setters take `&mut self`, on the box before it is shared.
unsafe impl Shared for Process {}

const ENDING: u64 = 1 << 63;

fn pack(status: ExitStatus) -> u64 {
    ENDING | (u64::from(status.kind) & 0x7fff_ffff) << 32 | u64::from(status.code as u32)
}

impl Process {
    /// Sentinel written into [`Process::magic`] at construction.
    pub const MAGIC: u64 = 0x5072_6f63_4f62_6a21; // "ProcObj!"

    /// Allocate a process object with **no** address space, refcount one.
    pub fn try_new(pid: u32) -> Result<KBox<Self>, AllocError> {
        KBox::try_new(Self {
            header: Header::new(),
            pid,
            magic: Self::MAGIC,
            address_space: None,
            notification_channel: None,
            parent_notif: None,
            namespace: None,
            syscaps: SysCaps::empty(),
            ending: AtomicU64::new(0),
        })
    }

    /// Allocate a userspace process around an already-populated address space, holding
    /// `syscaps`: init gets [`SysCaps::all`], a spawned child `parent.syscaps & args.syscaps`.
    pub fn try_new_user(pid: u32, address_space: AddressSpace, syscaps: SysCaps) -> Result<KBox<Self>, AllocError> {
        #[cfg(test)]
        MADE_WITH.with(|c| c.set(syscaps));
        KBox::try_new(Self {
            header: Header::new(),
            pid,
            magic: Self::MAGIC,
            address_space: Some(address_space),
            notification_channel: None,
            parent_notif: None,
            namespace: None,
            syscaps,
            ending: AtomicU64::new(0),
        })
    }

    /// This process's ambient system capabilities. Immutable after construction.
    pub fn syscaps(&self) -> SysCaps {
        self.syscaps
    }

    /// Record that the process is exiting with `status`, unless a thread asked first, and answer
    /// the status it exits with.
    pub fn begin_ending(&self, status: ExitStatus) -> ExitStatus {
        let _ = self.ending.compare_exchange(0, pack(status), Ordering::AcqRel, Ordering::Acquire);
        self.ending().unwrap_or(status)
    }

    /// The status the process is exiting with, once a thread has asked it to.
    pub fn ending(&self) -> Option<ExitStatus> {
        let v = self.ending.load(Ordering::Acquire);
        (v != 0).then_some(ExitStatus { kind: (v >> 32) as u32 & 0x7fff_ffff, code: v as u32 as i32 })
    }

    /// The process identifier.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// `true` iff the self-check sentinel is intact.
    pub fn magic_ok(&self) -> bool {
        self.magic == Self::MAGIC
    }

    /// Physical root of the address space (the page-table root a thread loads), if any.
    pub fn address_space_root(&self) -> Option<PhysAddr> {
        self.address_space.as_ref().map(|a| a.root())
    }

    /// This process's address space, if any, reached through an `ObjectRef` without ownership.
    pub fn address_space(&self) -> Option<&AddressSpace> {
        self.address_space.as_ref()
    }

    /// Page in what a mapping puts at `addr`, for the process whose thread runs, **with no lock
    /// held**. A file's page not resident is filled only if `may_wait`, the thread parked on the fill.
    pub fn page_in(&self, addr: VirtAddr, access: FaultAccess, may_wait: bool) -> PageIn {
        let Some(asp) = self.address_space() else {
            return PageIn::Refused;
        };
        match asp.fault_in(addr, access) {
            FaultIn::Mapped => PageIn::Retry,
            // Each step a fresh hold of the address space's lock, never nested with the file cache's.
            FaultIn::FileBacked => {
                let Some((file_obj, index)) = asp.file_backing(addr) else {
                    return PageIn::Refused;
                };
                // Held from fetching the frame until its PTE is in, so no `IO_NOCACHE` lets it go.
                let running = file_obj.running();
                let frame = match may_wait {
                    true => FileObject::fault_in_page(&file_obj, index),
                    false => match file_obj.resident_page(index) {
                        Some(frame) => Some(frame),
                        None => return PageIn::Unread,
                    },
                };
                match frame.map(|frame| asp.map_file_page(addr, &file_obj, index, frame, &running)) {
                    Some(FilePage::Mapped | FilePage::Changed) => PageIn::Retry,
                    _ => PageIn::Refused,
                }
            }
            _ => PageIn::Refused,
        }
    }

    /// Attach the notification channel; the box is not yet shared, so `&mut self` is exclusive.
    pub fn set_notification_channel(&mut self, chan: Ref<NotificationChannel>) {
        self.notification_channel = Some(chan);
    }

    /// The attached channel, borrowed: the fault path must **not** clone or drop a reference under
    /// the scheduler lock, and this `Process`'s own keeps the channel alive as long as the borrow.
    pub fn notification_channel(&self) -> Option<&NotificationChannel> {
        self.notification_channel.as_deref()
    }

    /// Clone the channel reference; spawn gives it to a child as its `parent_notif`.
    pub fn notification_channel_ref(&self) -> Option<Ref<NotificationChannel>> {
        self.notification_channel.clone()
    }

    /// Attach the root [`Namespace`](crate::object::Namespace); the box is not yet shared, so
    /// `&mut self` is exclusive.
    pub fn set_namespace(&mut self, ns: ObjectRef) {
        self.namespace = Some(ns);
    }

    /// Clone the root-namespace reference; spawn gives a child its inherited namespace this way.
    pub fn namespace_ref(&self) -> Option<ObjectRef> {
        self.namespace.clone()
    }

    /// Attach the **parent's** notification channel at spawn; the boot parent never sets it.
    pub fn set_parent_notif(&mut self, chan: Ref<NotificationChannel>) {
        self.parent_notif = Some(chan);
    }

    /// The parent's channel, borrowed by the exit path to enqueue `ChildExited`, as
    /// [`notification_channel`](Self::notification_channel) is.
    pub fn parent_notif(&self) -> Option<&NotificationChannel> {
        self.parent_notif.as_deref()
    }

    /// This process's pid, the `child` of the `ChildExited` the reap path builds.
    pub fn pid_u32(&self) -> u32 {
        self.pid
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mm::addr_space::AddressSpace;
    use crate::mm::test_support::init_global_heap;

    #[test]
    fn try_new_has_no_address_space() {
        init_global_heap();
        let p = Process::try_new(7).unwrap();
        assert_eq!(p.pid(), 7);
        assert!(p.magic_ok());
        assert!(p.address_space_root().is_none());
    }

    #[test]
    fn the_first_exit_asked_for_is_the_one_a_process_ends_with() {
        init_global_heap();
        let p = Process::try_new(7).unwrap();
        assert_eq!(p.ending(), None);
        let first = ExitStatus { kind: 2, code: -11 };
        assert_eq!(p.begin_ending(first), first);
        assert_eq!(p.begin_ending(ExitStatus { kind: 0, code: 3 }), first);
        assert_eq!(p.ending(), Some(first));
    }

    #[test]
    fn try_new_user_carries_a_loadable_address_space() {
        init_global_heap();
        let asp = AddressSpace::new().unwrap();
        let root = asp.root();
        let p = Process::try_new_user(1, asp, crate::libkern::SysCaps::empty()).unwrap();
        assert_eq!(p.pid(), 1);
        assert!(p.magic_ok());
        assert_eq!(p.address_space_root(), Some(root));
        assert!(root.is_page_aligned() && root.as_u64() != 0);
    }

    #[test]
    fn notification_channel_attach_and_borrow() {
        use crate::object::header::test_probe;
        init_global_heap();
        test_probe::reset();
        let mut p = Process::try_new(1).unwrap();
        assert!(p.notification_channel().is_none());
        let chan_ref = Ref::new(NotificationChannel::try_new().unwrap());
        let chan = chan_ref.as_ptr();
        p.set_notification_channel(chan_ref);
        assert_eq!(p.notification_channel().map(core::ptr::from_ref), Some(chan.cast_const()));
        assert_eq!(test_probe::notification_channel_destroys(), 0);
        drop(p);
        assert_eq!(test_probe::notification_channel_destroys(), 1);
    }

    #[test]
    fn namespace_attach_is_owned_and_released_on_drop() {
        use crate::object::Namespace;
        use crate::object::header::test_probe;
        init_global_heap();
        test_probe::reset();
        let mut p = Process::try_new(1).unwrap();
        assert!(p.namespace_ref().is_none());
        let ns_ref = ObjectRef::new(Namespace::try_new().unwrap());
        let ns = ns_ref.as_ptr();
        p.set_namespace(ns_ref);
        let cloned = p.namespace_ref().expect("namespace attached");
        assert_eq!(cloned.as_ptr(), ns);
        drop(cloned);
        assert_eq!(test_probe::namespace_destroys(), 0);
        drop(p);
        assert_eq!(test_probe::namespace_destroys(), 1);
    }

    #[test]
    fn a_page_is_paged_in_where_its_mapping_gives_one_and_nothing_must_wait() {
        use crate::mm::vmm::{Protection, VAddrRange, Vma};
        use crate::object::file_object::Producer;
        init_global_heap();
        let page = crate::mm::PAGE_SIZE as u64;
        let at = |n: u64| VAddrRange::new(VirtAddr::new(n * page), VirtAddr::new((n + 1) * page)).unwrap();
        let asp = AddressSpace::new().unwrap();
        asp.map_vma_lazy(KBox::try_new(Vma::new(at(4), Protection::USER)).unwrap()).unwrap();
        let file = Ref::new(FileObject::try_new(page as usize, Producer::Stub { base: 0 }).unwrap());
        assert!(asp.map_file(at(6), Protection::USER, file, 0).is_ok());
        let p = Process::try_new_user(9, asp, crate::libkern::SysCaps::empty()).unwrap();
        let paged = |n: u64, access| p.page_in(VirtAddr::new(n * page + 8), access, false);
        assert_eq!(paged(4, FaultAccess::Read), PageIn::Retry, "anonymous memory");
        assert!(p.address_space().unwrap().translate(VirtAddr::new(4 * page)).is_some());
        assert_eq!(paged(4, FaultAccess::Write), PageIn::Refused, "not for an access the mapping forbids");
        assert_eq!(paged(5, FaultAccess::Read), PageIn::Refused, "no mapping");
        assert_eq!(paged(6, FaultAccess::Read), PageIn::Unread, "a file's page it would have to wait for");
        let none = Process::try_new(7).unwrap().page_in(VirtAddr::new(page), FaultAccess::Read, true);
        assert_eq!(none, PageIn::Refused);
    }

    #[test]
    fn drop_tears_down_the_address_space() {
        init_global_heap();
        for pid in 0..16u32 {
            let asp = AddressSpace::new().unwrap();
            let _ = Process::try_new_user(pid, asp, crate::libkern::SysCaps::empty()).unwrap();
        }
    }
}
