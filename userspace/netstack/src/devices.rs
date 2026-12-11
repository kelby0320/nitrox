//! **The NICs the device manager hands over** (`rsproto-devices-ops.md`): what each message on the
//! subscription to `/svc/devices/net` is.

use libkern::device::{DeviceKind, DeviceRecord};
use librsproto::devices::{
    OP_DEVICES_ARRIVED, OP_DEVICES_DEPARTED, OP_DEVICES_SETTLED, parse_arrived, parse_departed, parse_settled,
};

/// A message on the subscription, classified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// A NIC, whose node came with it.
    Arrived(DeviceRecord),
    /// A device that is no NIC; its node is closed.
    NotNet(u32, DeviceKind),
    /// The replay is over: this many arrived.
    Settled(u32),
    /// The device with this registry id has gone.
    Departed(u32),
    /// An unknown op, a body of the wrong size, or an arrival without exactly one node.
    Malformed,
}

/// Classify a message by its `op`, `body` and how many handles it carried.
pub fn notice(op: u16, body: &[u8], handles: usize) -> Notice {
    match op {
        OP_DEVICES_ARRIVED if handles == 1 => match parse_arrived(body).and_then(DeviceRecord::read) {
            Some(r) if r.kind() == DeviceKind::Network => Notice::Arrived(r),
            Some(r) => Notice::NotNet(r.id, r.kind()),
            None => Notice::Malformed,
        },
        OP_DEVICES_SETTLED if handles == 0 => parse_settled(body).map_or(Notice::Malformed, Notice::Settled),
        OP_DEVICES_DEPARTED if handles == 0 => parse_departed(body).map_or(Notice::Malformed, Notice::Departed),
        _ => Notice::Malformed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use librsproto::devices::{RECORD_LEN, build_arrived, build_departed, build_settled};

    fn arrived(id: u32, kind: DeviceKind) -> std::vec::Vec<u8> {
        let mut record = [0u8; RECORD_LEN];
        record[..4].copy_from_slice(&id.to_le_bytes());
        record[8..12].copy_from_slice(&(kind as u32).to_le_bytes());
        let mut body = [0u8; RECORD_LEN];
        let n = build_arrived(&mut body, &record).unwrap();
        body[..n].to_vec()
    }

    #[test]
    fn a_nic_arrives_with_its_node_and_nothing_else_is_taken() {
        let nic = arrived(5, DeviceKind::Network);
        assert!(matches!(notice(OP_DEVICES_ARRIVED, &nic, 1), Notice::Arrived(r) if r.id == 5));
        assert_eq!(notice(OP_DEVICES_ARRIVED, &nic, 0), Notice::Malformed, "with no node");
        assert_eq!(notice(OP_DEVICES_ARRIVED, &nic, 2), Notice::Malformed);
        let kbd = arrived(6, DeviceKind::Keyboard);
        assert_eq!(notice(OP_DEVICES_ARRIVED, &kbd, 1), Notice::NotNet(6, DeviceKind::Keyboard));
        let mut body = [0u8; 8];
        let n = build_settled(&mut body, 2).unwrap();
        assert_eq!(notice(OP_DEVICES_SETTLED, &body[..n], 0), Notice::Settled(2));
        let n = build_departed(&mut body, 5).unwrap();
        assert_eq!(notice(OP_DEVICES_DEPARTED, &body[..n], 0), Notice::Departed(5));
        assert_eq!(notice(OP_DEVICES_DEPARTED, &body[..n], 1), Notice::Malformed);
        assert_eq!(notice(0x0F7F, &[], 0), Notice::Malformed);
    }
}
