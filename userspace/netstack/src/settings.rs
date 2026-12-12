//! **`/system/network.toml`**, the machine's network settings (`docs/spec/network-toml-schema.md`):
//! today, the name servers asked before any lease's.

use alloc::vec::Vec;
use core::net::Ipv4Addr;
use libinittoml::toml_lite;
use smoltcp::wire::{IpAddress, IpEndpoint};

/// Where the settings are.
pub const PATH: &str = "/system/network.toml";

/// Why the settings were not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Not TOML this reader reads, at this line.
    Toml(usize),
    /// A `[[dns]]` entry whose `address` is not a host's, or whose `port` is not 1 to 65,535.
    Server(usize),
}

/// **The `[[dns]]` entries' servers**, in order, each an `address` and a `port`, 53 if none.
pub fn name_servers(text: &str) -> Result<Vec<IpEndpoint>, Refused> {
    let doc = toml_lite::parse(text).map_err(|e| Refused::Toml(e.line))?;
    let mut servers = Vec::new();
    for (i, entry) in doc.array("dns").iter().enumerate() {
        let address = entry.table.get_str("address").and_then(|a| a.parse::<Ipv4Addr>().ok());
        let host = address.filter(|a| !(a.is_unspecified() || a.is_broadcast() || a.is_multicast()));
        let port = match entry.table.get("port") {
            None => Some(53),
            Some(p) => p.as_integer().and_then(|p| u16::try_from(p).ok()).filter(|&p| p != 0),
        };
        match (host, port) {
            (Some(a), Some(p)) => servers.push(IpEndpoint::new(IpAddress::Ipv4(a), p)),
            _ => return Err(Refused::Server(i + 1)),
        }
    }
    Ok(servers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_dns_entry_is_a_server_in_order_port_53_if_none() {
        let text = "# the gate's\n[[dns]]\naddress = \"10.0.2.2\"\nport = 47053\n\n[[dns]]\naddress = \"10.0.2.3\"\n";
        let servers = name_servers(text).unwrap();
        let at = |a: [u8; 4], p| IpEndpoint::new(IpAddress::Ipv4(Ipv4Addr::from(a)), p);
        assert_eq!(servers, [at([10, 0, 2, 2], 47053), at([10, 0, 2, 3], 53)]);
        assert_eq!(name_servers(""), Ok(Vec::new()), "no entry, no server");
    }

    #[test]
    fn an_entry_that_is_no_server_refuses_the_file() {
        for bad in [
            "[[dns]]\naddress = \"10.0.2\"\n",
            "[[dns]]\naddress = \"0.0.0.0\"\n",
            "[[dns]]\nport = 53\n",
            "[[dns]]\naddress = \"10.0.2.2\"\nport = 0\n",
            "[[dns]]\naddress = \"10.0.2.2\"\nport = 65536\n",
            "[[dns]]\naddress = \"10.0.2.2\"\nport = \"53\"\n",
        ] {
            assert_eq!(name_servers(bad), Err(Refused::Server(1)), "{bad}");
        }
        assert!(matches!(name_servers("[[dns]\n"), Err(Refused::Toml(1))));
    }
}
