//! `test-interactive`'s network: a session's `/dev/net`, what it refuses, the `net-listen` grant,
//! a restart of `netstack` the session survives, and the authorities `fetch` trusts. The host's side
//! is `net_peers`'.

use crate::*;

/// The steps of 20e2. The number that ran.
pub(crate) fn interactive_network(s: &mut Session) -> R<usize> {
    // 20e2. **The session's `/dev/net`**, `netstack`'s session endpoint.
    //       (a) The machine's NIC, leased from QEMU's network.
    s.send("format(\"leased={}\", (net | filter state == \"leased\" | count))")?;
    s.expect("leased=1")?;
    s.expect("/home>")?;
    //       (b) A name from the host's DNS server, and a line through its echo server and back.
    s.send("format(\"gate={}\", (lookup --server 10.0.2.2:47053 gate.nitrox.test | filter address == \"10.0.2.99\" | count))")?;
    s.expect("gate=1")?;
    s.expect("/home>")?;
    s.send("format(\"echoed={}\", (\"over-the-wire\" | connect 10.0.2.2:47007 | count))")?;
    s.expect("echoed=1")?;
    s.expect("/home>")?;
    //       (c) **Listening is refused a session**, whose endpoint answers no `tcp-listen`.
    s.send("connect --listen 8080")?;
    s.expect("listening needs the net-listen grant")?;
    s.expect("/home>")?;
    //       (d) **And granted to a view**: `admin`'s `net-listen` binds the route to the whole
    //           endpoint at `/dev/net`. Ctrl-C ends the wait.
    with_admin_asked(s, "connect --listen 8080")?;
    s.expect("connect: listening on 8080")?;
    s.send_raw("\x03")?;
    s.expect_all(&["view: alice admin connect — exited", "/home>"])?;
    //       (e) **A restart the session survives**: `service-mgr` derives the session endpoint
    //           again, and the route the session bound at login reaches it.
    with_admin_asked(s, "service --restart netstack")?;
    s.expect("service: restarted netstack")?;
    s.expect("/home>")?;
    s.send("format(\"nics={}\", (net | count))")?;
    s.expect("nics=1")?;
    s.expect("/home>")?;
    //       (f) **The session's `/system/tls`**, the profile's projection of each package's `tls/`,
    //           which a release image's packages leave empty.
    s.send("format(\"authorities={}\", (list /system/tls | count))")?;
    s.expect("authorities=0")?;
    s.expect("/home>")?;
    println!(
        "  ok: a session's /dev/net connects and resolves, refuses a listener, and survives a restart; its \
         /system/tls lists"
    );
    Ok(1)
}
