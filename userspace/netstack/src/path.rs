//! **What a lookup asks for**: a resolve's suffix under netstack's endpoint, parsed. A path no
//! socket has is `NotFound`; one whose address or port does not parse is `InvalidArgument`.

use core::net::Ipv4Addr;

/// A suffix, understood.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked<'a> {
    /// `interfaces.tsm`.
    Interfaces,
    /// `tcp/<address>:<port>`: a connection.
    Tcp(Ipv4Addr, u16),
    /// `tcp-listen/<port>`, on every interface, or `tcp-listen/<address>:<port>`, on the one holding
    /// the address: a listener. Port 0 is one the server picks.
    TcpListen(Option<Ipv4Addr>, u16),
    /// `udp`, on a port the server picks, with `udp/<address>:<port>`'s default peer if given.
    Udp(Option<(Ipv4Addr, u16)>),
    /// `udp-bind/<port>` or `udp-bind/<address>:<port>`, as `tcp-listen`.
    UdpBind(Option<Ipv4Addr>, u16),
    /// `ping/<address>`.
    Ping(Ipv4Addr),
    /// `dns/<name>.tsm`.
    Dns(&'a str),
    /// `dns-via/<address>:<port>/<name>.tsm`.
    DnsVia(Ipv4Addr, u16, &'a str),
    /// `session-endpoint`: an endpoint of the server's own for sessions, which `service-mgr` asks for.
    SessionEndpoint,
}

impl Asked<'_> {
    /// **Whether a session's endpoint answers it**: not a listener, a port of the caller's choosing,
    /// or another endpoint. Listening is the `net-listen` grant's.
    pub fn sessions(&self) -> bool {
        !matches!(self, Asked::TcpListen(..) | Asked::UdpBind(..) | Asked::SessionEndpoint)
    }
}

/// Why a suffix is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unasked {
    /// No such path.
    NotFound,
    /// A known path whose address or port does not parse, or is no host's.
    Malformed,
}

/// Parse `suffix`.
pub fn parse(suffix: &[u8]) -> Result<Asked<'_>, Unasked> {
    let s = core::str::from_utf8(suffix).map_err(|_| Unasked::NotFound)?;
    let Some((head, r)) = s.split_once('/') else {
        return match s {
            "interfaces.tsm" => Ok(Asked::Interfaces),
            "udp" => Ok(Asked::Udp(None)),
            "session-endpoint" => Ok(Asked::SessionEndpoint),
            _ => Err(Unasked::NotFound),
        };
    };
    match head {
        "tcp" => endpoint(r).map(|(a, p)| Asked::Tcp(a, p)),
        "tcp-listen" => bound(r).map(|(a, p)| Asked::TcpListen(a, p)),
        "udp" => endpoint(r).map(|e| Asked::Udp(Some(e))),
        "udp-bind" => bound(r).map(|(a, p)| Asked::UdpBind(a, p)),
        "ping" => host(r).map(Asked::Ping),
        "dns" => name(r).map(Asked::Dns),
        "dns-via" => {
            let (server, n) = r.split_once('/').ok_or(Unasked::Malformed)?;
            let (a, p) = endpoint(server)?;
            name(n).map(|n| Asked::DnsVia(a, p, n))
        }
        _ => Err(Unasked::NotFound),
    }
}

/// `<name>.tsm`, a name [`valid`](crate::dns::codec::valid) to ask.
fn name(s: &str) -> Result<&str, Unasked> {
    s.strip_suffix(".tsm").filter(|n| crate::dns::codec::valid(n)).ok_or(Unasked::Malformed)
}

/// `a.b.c.d:port`, a host's address and a port not 0.
fn endpoint(s: &str) -> Result<(Ipv4Addr, u16), Unasked> {
    let (a, p) = s.rsplit_once(':').ok_or(Unasked::Malformed)?;
    Ok((host(a)?, port(p)?))
}

/// A listener's `<port>` or `<address>:<port>`, the port 0 to 65,535.
fn bound(s: &str) -> Result<(Option<Ipv4Addr>, u16), Unasked> {
    match s.rsplit_once(':') {
        Some((a, p)) => Ok((Some(host(a)?), any_port(p)?)),
        None => Ok((None, any_port(s)?)),
    }
}

/// A port, 1 to 65,535.
fn port(s: &str) -> Result<u16, Unasked> {
    Some(any_port(s)?).filter(|&p| p != 0).ok_or(Unasked::Malformed)
}

/// A port, 0 to 65,535, in decimal digits alone: `str::parse` takes a `+`.
fn any_port(s: &str) -> Result<u16, Unasked> {
    let digits = !s.is_empty() && s.len() <= 5 && s.bytes().all(|b| b.is_ascii_digit());
    let n: u32 = if digits { s.parse().map_err(|_| Unasked::Malformed)? } else { u32::MAX };
    u16::try_from(n).map_err(|_| Unasked::Malformed)
}

/// A dotted quad that is a host's: not unspecified, broadcast or multicast.
fn host(s: &str) -> Result<Ipv4Addr, Unasked> {
    let a: Ipv4Addr = s.parse().map_err(|_| Unasked::Malformed)?;
    let host = !(a.is_unspecified() || a.is_broadcast() || a.is_multicast());
    host.then_some(a).ok_or(Unasked::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);

    #[test]
    fn each_path_parses_to_its_socket() {
        assert_eq!(parse(b"interfaces.tsm"), Ok(Asked::Interfaces));
        assert_eq!(parse(b"tcp/10.0.2.2:7"), Ok(Asked::Tcp(HOST, 7)));
        assert_eq!(parse(b"tcp-listen/8080"), Ok(Asked::TcpListen(None, 8080)));
        let lo = Ipv4Addr::LOCALHOST;
        assert_eq!(parse(b"tcp-listen/127.0.0.1:0"), Ok(Asked::TcpListen(Some(lo), 0)), "port 0, the server's pick");
        assert_eq!(parse(b"tcp-listen/0"), Ok(Asked::TcpListen(None, 0)));
        assert_eq!(parse(b"udp-bind/127.0.0.1:53"), Ok(Asked::UdpBind(Some(lo), 53)));
        assert_eq!(parse(b"tcp/127.0.0.1:7"), Ok(Asked::Tcp(lo, 7)), "loopback is a host's");
        assert_eq!(parse(b"udp"), Ok(Asked::Udp(None)));
        assert_eq!(parse(b"udp/10.0.2.2:53"), Ok(Asked::Udp(Some((HOST, 53)))));
        assert_eq!(parse(b"udp-bind/65535"), Ok(Asked::UdpBind(None, 65_535)));
        assert_eq!(parse(b"ping/10.0.2.2"), Ok(Asked::Ping(HOST)));
        assert_eq!(parse(b"dns/gate.nitrox.test.tsm"), Ok(Asked::Dns("gate.nitrox.test")));
        assert_eq!(parse(b"dns-via/10.0.2.2:53/x.test.tsm"), Ok(Asked::DnsVia(HOST, 53, "x.test")));
        assert_eq!(parse(b"session-endpoint"), Ok(Asked::SessionEndpoint));
    }

    #[test]
    fn a_session_is_answered_all_but_a_listener_a_port_it_picks_and_an_endpoint() {
        let refused =
            ["tcp-listen/80", "udp-bind/53", "tcp-listen/127.0.0.1:0", "udp-bind/127.0.0.1:0", "session-endpoint"];
        for p in refused {
            assert!(!parse(p.as_bytes()).unwrap().sessions(), "{p}");
        }
        for p in ["tcp/10.0.2.2:7", "udp", "udp/10.0.2.2:53", "ping/10.0.2.2", "dns/x.tsm", "interfaces.tsm"] {
            assert!(parse(p.as_bytes()).unwrap().sessions(), "{p}");
        }
    }

    #[test]
    fn a_path_no_socket_has_is_not_found() {
        for p in ["", "tcp", "interfaces.tsm/x", "dnsx/x.tsm", "tcpx/1.2.3.4:5", "ping"] {
            assert_eq!(parse(p.as_bytes()), Err(Unasked::NotFound), "{p}");
        }
        assert_eq!(parse(b"tcp/"), Err(Unasked::Malformed));
        assert_eq!(parse(b"udp/"), Err(Unasked::Malformed));
        assert_eq!(parse(b"\xff"), Err(Unasked::NotFound));
    }

    #[test]
    fn an_address_or_port_that_is_no_hosts_is_malformed() {
        for p in [
            "tcp/10.0.2.2:0",
            "tcp/10.0.2.2:65536",
            "tcp/10.0.2.2:+80",
            "tcp/10.0.2.2:",
            "tcp/10.0.2.2",
            "tcp/10.0.2:7",
            "tcp/10.0.2.256:7",
            "tcp/0.0.0.0:7",
            "tcp/255.255.255.255:7",
            "tcp/224.0.0.1:7",
            "tcp/10.0.2.2:7:7",
            "tcp-listen/65536",
            "tcp-listen/080x",
            "tcp-listen/0.0.0.0:80",
            "tcp-listen/127.0.0.1:",
            "udp-bind/",
            "ping/10.0.2.2:7",
            "dns/x.test",
            "dns/.tsm",
            "dns/a..b.tsm",
            "dns-via/10.0.2.2/x.tsm",
            "dns-via/10.0.2.2:0/x.tsm",
        ] {
            assert_eq!(parse(p.as_bytes()), Err(Unasked::Malformed), "{p}");
        }
        assert_eq!(parse(b"tcp/10.0.2.2:65535"), Ok(Asked::Tcp(HOST, 65_535)), "the bound's own neighbour");
        assert_eq!(parse(b"tcp/10.0.2.2:1"), Ok(Asked::Tcp(HOST, 1)));
    }
}
