//! `sys_io_submit`'s query: the device's answer written at once, or refused at submission.

use super::*;
use crate::libkern::io_op::{IoOp, IoOpcode};
use crate::object::device_node::{CharBackend, ResourceDescriptor};

const PID: u32 = 4613;

fn no_read(_: &Ref<MemoryObject>, _: &Ref<PendingOperation>, _: u64, _: u64, _: u64, _: *mut ()) -> Result<(), KError> {
    Err(KError::Unsupported)
}

/// A node's answer: sixteen bytes of `7`, or a refusal for a buffer too small for them.
fn answer(buffer: &MemoryObject, buf_offset: u64, len: u64, _: *mut ()) -> Result<u64, KError> {
    if len < 16 {
        return Err(KError::InvalidArgument);
    }
    buffer.copy_in(buf_offset as usize, &[7; 16]);
    Ok(16)
}

fn node(query: Option<crate::object::device_node::CharQuery>) -> ObjectRef {
    let backend =
        CharBackend { submit_read: no_read, submit_write: None, ctx: core::ptr::null_mut(), act: None, query };
    ObjectRef::new(DeviceNode::try_new_net(ResourceDescriptor::ZERO, backend).unwrap())
}

fn query(node_h: RawHandle, buffer: RawHandle, offset: u64, flags: u32, length: u64) -> SysResult {
    let op = IoOp { opcode: IoOpcode::Query as u32, flags, buffer: buffer.0, buf_offset: 8, offset, length };
    super::submit::submit_op(node_h.0, &op, PID)
}

#[test]
fn a_query_answers_at_once_and_is_refused_at_submission_otherwise() {
    init_global_heap();
    global::init_for_tests();
    let buf = Ref::new(MemoryObject::try_new(4096).unwrap());
    let buffer = global::get().install(PID, buf.clone().erase(), Rights::MAP_WRITE).unwrap();
    let net = global::get().install(PID, node(Some(answer)), Rights::READ).unwrap();

    let h = query(net, buffer, 0, 0, 16).expect("answered");
    let found = global::get().lookup(RawHandle(h as u64), PID, Rights::WAIT).unwrap();
    let po = found.object.downcast::<PendingOperation>().ok().unwrap();
    assert_eq!(crate::sched::pending_op_completion(&po), (0, 16), "completed with the bytes written");
    let mut got = [0u8; 16];
    buf.copy_out(8, &mut got);
    assert_eq!(got, [7; 16], "at the buffer's offset");
    drop(po);
    drop(global::get().close(RawHandle(h as u64), PID).unwrap());

    assert_eq!(query(net, buffer, 1, 0, 16), Err(KError::InvalidArgument), "an offset");
    assert_eq!(query(net, buffer, 0, 1, 16), Err(KError::InvalidArgument), "a flag");
    assert_eq!(query(net, buffer, 0, 0, 15), Err(KError::InvalidArgument), "too small for the answer");
    assert_eq!(query(net, buffer, 0, 0, 0), Err(KError::InvalidArgument), "nothing to write into");
    assert_eq!(query(net, buffer, 0, 0, 4096), Err(KError::InvalidArgument), "past the buffer");
    let unread = global::get().install(PID, node(Some(answer)), Rights::WRITE).unwrap();
    assert_eq!(query(unread, buffer, 0, 0, 16), Err(KError::NoAccess), "a node not held READ");
    let mute = global::get().install(PID, node(None), Rights::READ).unwrap();
    assert_eq!(query(mute, buffer, 0, 0, 16), Err(KError::Unsupported), "a node with nothing to say");
    assert_eq!(global::close_all_owned_by(PID), 4, "the nodes and the buffer: no refusal left an operation");
}
