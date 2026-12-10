# smoltcp 0.14.0, vendored with our fixes

This directory is **smoltcp 0.14.0 as crates.io published it**, then each change below as a commit
of its own. Phase 8 Part B.1 of Nitrox's plan says why it is vendored, and the decision log's entry
of 2026-12-09.

- **The published crate**: `smoltcp-0.14.0.crate`, 379,536 bytes, SHA-256
  `b6f8b28ad56c6e35524a37dd492af5d1a47e31e1a4d175cd12f89c075f01980f`, the value crates.io's API and
  its index both give. Its `.cargo_vcs_info.json` names upstream's commit `cbfe05f8`, the `v0.14.0`
  tag.
- **Every file of it is here, unchanged but by the commits below**, its `.gitignore`'s `Cargo.lock`
  among them. `git log -p -- third_party/smoltcp` shows each change.
- **Upstream closes a pull request with LLM-written content** (its template, 2026-11-13), and
  Nitrox's code is written that way, so these fixes stay here.
- **Each change is held by a test that fails without it, alone**: a fix by one in
  `userspace/netstack`, at smoltcp's public API. smoltcp's own suite runs over them too, in
  `cargo xtask test`, from this directory with the lock it published.

| Change | Upstream | The test |
|---|---|---|
| **`alloc` names `managed/alloc` alone**, in `Cargo.toml`, not `defmt?/alloc` too: a weak dependency feature, it put `defmt` and eight crates under it in our lockfile, which nothing builds | ours | the licence check (`cargo xtask test`), which fails on `defmt` with it back |
| **A listener an RST returns to LISTEN is reset**, as `listen()` leaves it, in `socket/tcp.rs`: it had kept what it last acknowledged and advertised, so a new SYN's window was measured against the old one, and a segment half the sequence space from it panicked; and a new handshake took the old one's MSS | #1266, its first | `a_listener_reset_in_syn_received_keeps_none_of_its_window` and `…_of_its_mss` |
| **The zero-window probe timer stops once the transmit buffer is empty**, in `socket/tcp.rs`: a connection closed into a zero window, its last byte and FIN acknowledged by a probe, sat in FIN-WAIT-2 with the timer running, and each dispatch sent a bare ACK without rewinding it, so `poll` never returned | #1266, its second | `a_close_acknowledged_into_a_zero_window_stops_probing` |
| **The receive window never ends before it starts**, in `socket/tcp.rs`: a FIN at the edge of a window the peer filled takes a sequence number and no room, so until it was acknowledged the window was inverted, and a segment half the sequence space from either edge was accepted and panicked | #1266, its third | `a_fin_filling_the_window_leaves_it_empty_not_inverted` |
| **A DHCP offer from a source that is not unicast is reached at its server identifier**, in `socket/dhcpv4.rs`, and refused if that is no unicast address either: its source became the server's address, so one from `0.0.0.0` had the renewal sent to no address, which the interface asserts against | #1225, its first | `a_dhcp_answer_from_no_address_is_reached_at_its_identifier` |
| **A lease keeps its router only if unicast**, in `socket/dhcpv4.rs`, as its DNS servers are filtered: a router that is not is reached through the neighbour cache, which asserts a unicast address. One off the subnet crashes nothing, and is the caller's to judge | #1225, its second | `a_lease_keeps_only_a_unicast_router` |

## Considered, and not carried

Each would be carried if an input still reached it through smoltcp's public API once the fixes above
are in; none does, so no test could fail without it, and a later release brings what upstream fixed.

- **#1223, `last_scaled_window`'s subtraction**, fixed on upstream's `main` since 0.14.0. It is
  called only in SYN-SENT, SYN-RECEIVED, ESTABLISHED and the FIN-WAITs, where what we acknowledge
  stays within what we advertised; a FIN at the edge moves the socket to CLOSE-WAIT, CLOSING or
  TIME-WAIT, where it is not called. The one way past was #1266's first defect, a listener keeping
  the edge of an old handshake. Upstream's own scenario, a window acknowledged as full and then a
  FIN, from ESTABLISHED and from FIN-WAIT-2, polls without panicking here.
- **#1261, a segment exactly 2^31 from the window**, whose sequence numbers compare either way. A
  window is at most 2^30, so such a segment is outside its other edge, unless the window is stale
  or inverted: #1266's first and third defects, whose inputs reached it (`socket/tcp.rs:1783`)
  and now do not.
- **#1227**, a receive buffer of 64 KiB or more with a peer that scales its window: Part C keeps
  every buffer under 64 KiB.
