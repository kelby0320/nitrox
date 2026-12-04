//! A handle's stat: its rights, object type, generation, size and id.

use super::*;
use crate::object::Thread;

/// `sys_handle_stat(h, out)` — write `HandleInfo` for `h` to `out`. Needs `INSPECT`. Returns 0.
pub(super) fn sys_handle_stat(h: u64, out: u64) -> SysResult {
    let uptr = UserMutPtr::<HandleInfo>::new(out).map_err(from_user_access)?;
    let pid = crate::sched::current_owner_pid();
    let info = stat_on(global::get(), RawHandle(h), pid)?;
    copy_to_user(uptr, &info).map_err(from_user_access)?;
    Ok(0)
}

/// Core of `sys_handle_stat`: build the `HandleInfo` for `h`, apart from the copy-out.
pub(super) fn stat_on(t: &HandleTable, h: RawHandle, pid: u32) -> Result<HandleInfo, KError> {
    let ok = t.lookup(h, pid, Rights::INSPECT).map_err(map_handle_err)?;
    let object_type = ok.object.object_type();
    let (_, _, generation) = h.decode();
    let (size, id) = (object_byte_size(&ok.object), object_id(&ok.object));
    Ok(HandleInfo::from_stat(object_type, ok.rights, generation, size, id))
}

/// The id in `HandleInfo.id`: a `Process`'s pid, a `Thread`'s tid, else `0`.
fn object_id(obj: &ObjectRef) -> u64 {
    match (obj.downcast_ref::<Process>(), obj.downcast_ref::<Thread>()) {
        (Some(process), _) => process.pid() as u64,
        (_, Some(thread)) => thread.tid() as u64,
        _ => 0,
    }
}

/// The byte size in `HandleInfo.size`, else `0`: a `MemoryObject`'s page-rounded size, a
/// `FileObject`'s exact size, a block `DeviceNode`'s capacity (an installer needs it).
fn object_byte_size(obj: &ObjectRef) -> u64 {
    if let Some(mo) = obj.downcast_ref::<MemoryObject>() {
        mo.size() as u64
    } else if let Some(file) = obj.downcast_ref::<FileObject>() {
        file.size() as u64
    } else if let Some(node) = obj.downcast_ref::<DeviceNode>() {
        node.block_info().byte_capacity()
    } else {
        0
    }
}
