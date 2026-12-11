//! **`/svc/net/interfaces.tsm`**: a row for each interface, which is what a person or a test reads
//! of the network. What an interface does not have is `Null`: a link down has no speed.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::net::Ipv4Addr;
use libstream::wire::{Schema, StreamFlags, Table, TypeModifiers, TypeTag, Value};
use smoltcp::time::Instant;

use crate::nic::Nic;

/// The table's columns.
pub fn schema() -> Schema {
    let (one, null) = (TypeModifiers::NONE, TypeModifiers::NULLABLE);
    Schema::new()
        .field("name", TypeTag::String, one)
        .field("mac", TypeTag::String, one)
        .field("link", TypeTag::Bool, one)
        .field("speed", TypeTag::Int, null)
        .field("duplex", TypeTag::String, null)
        .field("changes", TypeTag::Int, one)
        .field("state", TypeTag::String, one)
        .field("address", TypeTag::String, null)
        .field("router", TypeTag::String, null)
        .field("dns", TypeTag::String, null)
        .field("lease", TypeTag::Int, null)
}

/// `mac` as `52:54:00:4e:58:01`.
pub fn mac_text(mac: &[u8; 6]) -> String {
    let parts: Vec<String> = mac.iter().map(|b| format!("{b:02x}")).collect();
    parts.join(":")
}

/// The row of `nic`, called `name`, at `now`: speed in Mbit/s, and the lease's seconds left.
pub fn row(name: &str, nic: &Nic, now: Instant) -> Vec<Value> {
    let s = nic.state();
    let text = |t: String| Value::Str(t);
    let lease = nic.lease();
    let dns = lease.filter(|l| !l.dns.is_empty()).map(|l| {
        let all: Vec<String> = l.dns.iter().map(|d| format!("{d}")).collect();
        text(all.join(", "))
    });
    let left =
        lease.and_then(|l| l.ends).map(|e| Value::Int((e.total_micros() - now.total_micros()).max(0) / 1_000_000));
    vec_of([
        text(String::from(name)),
        text(mac_text(&s.mac)),
        Value::Bool(s.link),
        if s.link { Value::Int(i64::from(s.mbits)) } else { Value::Null },
        if s.link { text(String::from(if s.full_duplex { "full" } else { "half" })) } else { Value::Null },
        Value::Int(i64::from(s.changes)),
        text(String::from(nic.phase().word())),
        lease.map_or(Value::Null, |l| text(format!("{}", l.address))),
        lease.and_then(|l| l.router).map_or(Value::Null, |r| text(format!("{r}"))),
        dns.unwrap_or(Value::Null),
        left.unwrap_or(Value::Null),
    ])
}

fn vec_of<const N: usize>(values: [Value; N]) -> Vec<Value> {
    Vec::from(values)
}

/// **A name's table**: a row for each of its addresses, each good for `ttl` seconds more.
pub fn names(name: &str, addresses: &[Ipv4Addr], ttl: u32) -> Vec<u8> {
    let one = TypeModifiers::NONE;
    let schema = Schema::new().field("name", TypeTag::String, one).field("address", TypeTag::String, one).field(
        "ttl",
        TypeTag::Int,
        one,
    );
    let row = |a: &Ipv4Addr| {
        Vec::from([Value::Str(String::from(name)), Value::Str(format!("{a}")), Value::Int(i64::from(ttl))])
    };
    encode(schema, addresses.iter().map(row).collect())
}

/// The table of `rows`, encoded.
pub fn table(rows: Vec<Vec<Value>>) -> Vec<u8> {
    encode(schema(), rows)
}

fn encode(schema: Schema, rows: Vec<Vec<Value>>) -> Vec<u8> {
    let table = Table { flags: StreamFlags::NONE, schema, rows };
    let mut out = Vec::new();
    // A `Vec` sink cannot fail, and every row has the schema's shape by construction.
    let _ = table.encode(&mut out);
    out
}
