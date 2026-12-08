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

/// Where a header's length is: a `u16`, little-endian, as every `u16` in a record is.
pub const NET_HEADER_LEN_AT: usize = 0;
/// Where a header's kind is.
pub const NET_HEADER_KIND_AT: usize = 2;
/// Where a header's flags are.
pub const NET_HEADER_FLAGS_AT: usize = 3;
/// Where a state's MAC address is, six bytes.
pub const NET_STATE_MAC_AT: usize = 0;
/// Where a state's link is: `1` up.
pub const NET_STATE_LINK_AT: usize = 6;
/// Where a state's duplex is: `1` full.
pub const NET_STATE_DUPLEX_AT: usize = 7;
/// Where a state's speed is, in Mbit/s.
pub const NET_STATE_SPEED_AT: usize = 8;
/// Where a state's count of link changes is.
pub const NET_STATE_CHANGES_AT: usize = 10;

const _: () = assert!(NET_RECORD_MAX == NET_HEADER_LEN + NET_FRAME_MAX);
const _: () = assert!(NET_STATE_RECORD_LEN == NET_HEADER_LEN + NET_STATE_LEN);
