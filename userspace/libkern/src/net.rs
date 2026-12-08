//! **A `Net` node's records**, each behind a 4-byte header (`io-operation.md` § *Net nodes*).

/// A record's header: its payload's length (`u16`), its kind (`u8`), and a flags byte of zero.
pub const NET_HEADER_LEN: usize = 4;
/// A frame, its FCS stripped.
pub const NET_KIND_FRAME: usize = 0;
/// The NIC's state.
pub const NET_KIND_STATE: usize = 1;
/// The shortest frame: two addresses and a type.
pub const NET_FRAME_MIN: usize = 14;
/// The longest frame: 1,500 bytes behind a VLAN tag.
pub const NET_FRAME_MAX: usize = 1518;
/// The longest record, and so the shortest read.
pub const NET_RECORD_MAX: usize = 1522;
/// The most one read or write of a `Net` node moves.
pub const NET_IO_MAX: usize = 1 << 16;
/// A state's payload: MAC (6), link up (1), full duplex (1), Mbit/s (`u16`), link changes (`u16`).
pub const NET_STATE_LEN: usize = 12;
/// A whole state record: the shortest buffer a query takes.
pub const NET_STATE_RECORD_LEN: usize = 16;

const _: () = assert!(NET_RECORD_MAX == NET_HEADER_LEN + NET_FRAME_MAX);
const _: () = assert!(NET_STATE_RECORD_LEN == NET_HEADER_LEN + NET_STATE_LEN);
