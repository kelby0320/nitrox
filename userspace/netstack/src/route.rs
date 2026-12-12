//! **Which interface a destination leaves by, and which ephemeral port a socket takes.**

use core::net::Ipv4Addr;

use crate::nic::{Lease, Nic};

/// The first ephemeral port.
pub const EPHEMERAL: u16 = 49_152;

/// The first leased interface whose subnet holds `dst`, else the first with a default route; **for
/// `127/8`, the loopback alone, and only to the address it holds**, `127.0.0.1`: no NIC may send it,
/// and no other loopback address answers. A NIC's own address is not looped back
/// (`TODO(net-own-address-loopback)`).
pub fn choose(nics: &[Option<&mut Nic>], dst: Ipv4Addr) -> Option<usize> {
    choose_by(nics.iter().map(|n| n.as_ref().and_then(|n| n.lease())), dst)
}

fn choose_by<'a>(leases: impl Iterator<Item = Option<&'a Lease>> + Clone, dst: Ipv4Addr) -> Option<usize> {
    let on = |f: &dyn Fn(&Lease) -> bool| leases.clone().position(|l| l.is_some_and(f));
    if dst.is_loopback() {
        return on(&|l| l.address.address().is_loopback() && l.address.address() == dst);
    }
    on(&|l| l.address.contains_addr(&dst)).or_else(|| on(&|l| l.router.is_some()))
}

/// The leased interface whose address is `addr`.
pub fn holding(nics: &[Option<&mut Nic>], addr: Ipv4Addr) -> Option<usize> {
    nics.iter().position(|n| n.as_ref().and_then(|n| n.lease()).is_some_and(|l| l.address.address() == addr))
}

/// The server's own generator: an xorshift, seeded from `/dev/entropy` and stirred by each NIC's
/// seed, as a port guessed is half a forged segment.
#[derive(Debug)]
pub struct Ports(u64);

impl Ports {
    /// A generator from `seed`.
    pub fn new(seed: u64) -> Ports {
        Ports(seed | 1)
    }

    /// Stir `seed` in.
    pub fn mix(&mut self, seed: u64) {
        self.0 = (self.0 ^ seed.rotate_left(17)) | 1;
        self.draw();
    }

    /// The next number.
    pub fn draw(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// An ephemeral port none has, from a random start, or `None` if all are taken.
    pub fn pick(&mut self, taken: impl Fn(u16) -> bool) -> Option<u16> {
        let span = u32::from(u16::MAX - EPHEMERAL) + 1;
        let start = (self.draw() % u64::from(span)) as u32;
        (0..span).map(|i| EPHEMERAL + ((start + i) % span) as u16).find(|&p| !taken(p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;
    use smoltcp::wire::Ipv4Cidr;

    fn lease(a: [u8; 4], prefix: u8, router: Option<[u8; 4]>) -> Lease {
        let [w, x, y, z] = a;
        let router = router.map(|[w, x, y, z]| Ipv4Addr::new(w, x, y, z));
        Lease { address: Ipv4Cidr::new(Ipv4Addr::new(w, x, y, z), prefix), router, dns: Vec::new(), ends: None }
    }

    #[test]
    fn a_destination_leaves_by_its_subnet_else_the_first_default_route() {
        let first = lease([10, 0, 2, 15], 24, Some([10, 0, 2, 2]));
        let second = lease([192, 168, 7, 3], 24, None);
        let leases = [None, Some(&first), Some(&second)];
        let by = |a: [u8; 4]| choose_by(leases.iter().copied(), Ipv4Addr::from(a));
        assert_eq!(by([192, 168, 7, 1]), Some(2), "its subnet, though another has a default route");
        assert_eq!(by([10, 0, 2, 3]), Some(1));
        assert_eq!(by([8, 8, 8, 8]), Some(1), "the default route");
        let no_route = [Some(&second)];
        assert_eq!(choose_by(no_route.iter().copied(), Ipv4Addr::new(8, 8, 8, 8)), None);
        let both = [Some(&second), Some(&first)];
        assert_eq!(choose_by(both.iter().copied(), Ipv4Addr::new(8, 8, 8, 8)), Some(1), "the first with a route");
    }

    #[test]
    fn loopback_is_the_loopbacks_alone_and_never_a_default_routes() {
        let nic = lease([10, 0, 2, 15], 24, Some([10, 0, 2, 2]));
        let lo = lease([127, 0, 0, 1], 8, None);
        let by = |leases: &[Option<&Lease>], a: [u8; 4]| choose_by(leases.iter().copied(), Ipv4Addr::from(a));
        assert_eq!(by(&[Some(&nic), Some(&lo)], [127, 0, 0, 1]), Some(1));
        assert_eq!(by(&[Some(&nic), Some(&lo)], [127, 9, 9, 9]), None, "no other loopback address answers");
        assert_eq!(by(&[Some(&nic), None], [127, 0, 0, 1]), None, "not by the NIC's default route");
        let wide = lease([0, 0, 0, 0], 0, Some([10, 0, 2, 2]));
        assert_eq!(by(&[Some(&wide)], [127, 0, 0, 1]), None, "not by a NIC whose subnet holds it");
        assert_eq!(by(&[Some(&nic), Some(&lo)], [8, 8, 8, 8]), Some(0), "the loopback routes nothing else");
    }

    #[test]
    fn a_port_in_use_is_skipped_and_none_is_left_when_all_are() {
        let mut ports = Ports::new(7);
        let first = ports.pick(|_| false).unwrap();
        assert!(first >= EPHEMERAL);
        let mut again = Ports::new(7);
        let next = again.pick(|p| p == first).unwrap();
        assert_ne!(next, first, "the same start, the port in use passed over");
        assert_eq!(next, if first == u16::MAX { EPHEMERAL } else { first + 1 });
        assert_eq!(Ports::new(7).pick(|p| p != EPHEMERAL), Some(EPHEMERAL), "the last one free, found");
        assert_eq!(Ports::new(7).pick(|_| true), None);
    }

    #[test]
    fn a_mixed_seed_moves_the_sequence() {
        let (mut a, mut b) = (Ports::new(7), Ports::new(7));
        b.mix(99);
        assert_ne!(a.draw(), b.draw());
    }
}
