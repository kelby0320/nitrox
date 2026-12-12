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
    /// There, and not read, or not text.
    Unread,
    /// Not TOML this reader reads, at this line.
    Toml(usize),
    /// A `[[dns]]` entry whose `address` is not a host's, or whose `port` is not 1 to 65,535.
    Server(usize),
}

/// **The servers a read of the file names**: none for no file, and `Unread` for one that is there
/// and does not read, which is said rather than taken for none.
pub fn from_read(read: Result<Vec<u8>, libfs::FileError>) -> Result<Vec<IpEndpoint>, Refused> {
    match read {
        Err(libfs::FileError::NotFound) => Ok(Vec::new()),
        Err(_) => Err(Refused::Unread),
        Ok(bytes) => core::str::from_utf8(&bytes).map_err(|_| Refused::Unread).and_then(name_servers),
    }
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
    fn no_file_names_none_and_one_that_does_not_read_is_refused() {
        assert_eq!(from_read(Err(libfs::FileError::NotFound)), Ok(Vec::new()));
        assert_eq!(from_read(Err(libfs::FileError::TooLarge)), Err(Refused::Unread));
        assert_eq!(from_read(Err(libfs::FileError::Io(-40))), Err(Refused::Unread));
        assert_eq!(from_read(Ok(std::vec![0xff, 0xfe])), Err(Refused::Unread), "not text");
        assert_eq!(from_read(Ok(b"[[dns]]\naddress = \"10.0.2.3\"\n".to_vec())).map(|s| s.len()), Ok(1));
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
