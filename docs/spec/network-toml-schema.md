# Nitrox: Network settings schema (`network.toml`)

**Status: normative for what is built (2026-12-12), Phase 8 Part D.1.** Read by
[`netstack`](../../userspace/netstack) at its start (`netstack::settings`); see
[`networking.md`](../architecture/networking.md) and
[`phase-8-networking.md`](../planning/phase-8-networking.md) § *Part D*.

## Where it lives

`/system/network.toml`, on the root filesystem. **Read once, at the server's start**: a change
takes effect when `netstack` is next started, as `service --restart netstack` does.

**No file is no setting.** A file that does not read, as TOML or by the rules below, is said on
the kernel log and taken as none: `netstack` serves without it rather than not at all.

## `[[dns]]`, the name servers

Each entry is a **name server asked before any lease's**, in the order written; the leases' follow,
each server once ([`rsproto-net-ops.md`](rsproto-net-ops.md) § *Names*).

| Key | Type | |
|---|---|---|
| `address` | string, required | a dotted quad, a host's: not `0.0.0.0`, `255.255.255.255` or multicast |
| `port` | integer | 1 to 65,535; 53 if absent |

```toml
[[dns]]
address = "10.0.2.2"
port = 47053
```

**A release image names none**, so its leases' servers are asked. A test image names the gates' DNS
server on the host, so a name is looked up as any program looks one up
(`tools/xtask/src/image.rs`'s `network_toml`).
