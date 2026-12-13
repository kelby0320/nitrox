# userspace/service-mgr/CLAUDE.md

`service-mgr` workspace constraints. Loaded when Claude Code reads files under
`userspace/service-mgr/`.

## What service-mgr is

The userspace **service manager**: init spawns it once critical-path boot is stable,
and it then starts, supervises, and restarts the system's services. It is the
userspace supervisor that holds `BIND_NAMESPACE` and registers each service's
endpoint into the namespace (services never self-register — see
`docs/rationale/why-supervisor-registration.md`).

**It starts the system's servers** (administration Part E.1a, 2026-09-28): `auth-service`,
`logging-service`, `tty-server`, `clipboard-server`, the view broker, `device-mgr`,
`storage-service`, `input-server` and the compositor are declarations with an `endpoint`, which
`init` started and bound until then. Each endpoint is bound in `service-mgr`'s **registry** — a
namespace of its own, at `/<name>` — and each path in the root is bound once, to the server's
**route**: an endpoint of `service-mgr`'s own, one per server. A resolve there is answered with a
`SUBNAMESPACE` continuation into the registry, so **a restart rebinds only the registry** and
reaches every binding of the path. The login supervisors are handed the same routes (Part E.1b),
so that includes every session's. Three servers' routes lead to an endpoint the server minted for
sessions (`registry::DERIVED`), re-derived each time it comes up. A declaration's `routes` names
the servers a service is handed a route to at its start, as the view broker is `netstack`'s, and
its `profile` asks for a copy of the profile server's endpoint, which this manager keeps for it
beside the login supervisors' copies (a test image's `boot-probe`, to build a session's namespace). See
the design doc's § *Servers, and the registry*.

Design doc: **`docs/architecture/service-manager.md`** — read it before significant
work. The init/service-mgr boundary, the capability posture, the RS startup protocol,
and the slice plan all live there.

## Build environment

- **`#![no_std]` + `#![no_main]`.** The userspace target (`x86_64-unknown-nitrox`), whose spec
  makes it a static non-PIE ET_EXEC. Spawned by `init` from `/bin/service-mgr`, the profile
  server's projection of the store.
- **Stable Rust only.**
- **Layering:** unlike `init`/`eshell`, service-mgr **is** allowed the stateful
  runtime — it runs after the ecosystem is coming up, not in the pre-allocator
  critical path. Trajectory: `libkern` + `libheap` + `libos` + `librsproto` + `libstream`,
  eventual `std`. **Today it links `libkern`, `libheap`, `librsproto`, `libfs`, `libstream` and
  `libos`**: `libos` for every call to the kernel, and no raw syscall since pre-Phase-7 Part
  E.3; `librsproto` and `libfs` since administration Part E.1a, for the `SUBNAMESPACE` replies
  its endpoint answers and for reading its declarations, and `libstream` since Part E.2a, for
  the table `/svc/services/all.tsm`.

## Discipline

- **Never block on anything that can wait on `service-mgr`.** Every server's path resolves through
  its routes, so a `service-mgr` that sits in a wait of its own while a server resolves a path
  deadlocks the boot. Its main wait is `Mgr::run`'s: its notifications, every route, and each
  control channel that can still bring a message, with the nearest deadline as the timeout. A
  `Ready` awaited, a backoff, an `after` — each is a deadline there, and resolves are answered on
  every pass that their route signals, **at most `routes::PER_PASS` messages from a channel a
  pass**, requests or not: a client that keeps its ring full held the loop, and a ring left
  non-empty signals the next wait. A look at a control channel takes as many at most.
  The grace wait for an exit code and the lookup of a derived endpoint (`wait_codes`,
  `lookup_serving`) answer them too. The lookups it waits on outright
  (`lookup`: `/bin`, a server's log endpoint) reach the root filesystem, the profile server and
  servers already serving, none of which waits on it.
- **The wait set is budgeted**: the notification channel, `registry::MAX_ROUTES` routes, the
  handles serving `/svc/services` (`services::SLOTS`) and `registry::STARTING_ROOM` control
  channels that can still bring a message make the kernel's 32. **A wake reads only what
  signalled** (`service_mgr::wake`), bar two looks: a running service's channel is not in the
  set, and a death queues `ChildExited`, whose pass looks at every channel, and again whenever its
  wait for an exit code drains a code no death it found explains; one that can bring a message and
  found no room is read on every wake, and a wake comes each tick while one has none.
- **An admin request is answered once it has happened, never by a wait** (administration Part
  E.2): a stop is `Held` until the exit, a start until the `Ready`. A reply sent before the thing is
  done is a lie a gate cannot always catch; `boot-probe`'s services test reads the table straight
  after each answer.
- **Answer every resolve.** A forwarded resolve has no deadline: one dropped is a caller hung for
  good. A failed reply is answered with an error, and the endpoint's ring is `SERVE_DEPTH` (64)
  deep, because a full one answers the caller `WouldBlock` at once.
- **No `panic!()` in normal operation.** service-mgr is the supervisor; its death is a critical
  system fault: init reports it and does not respawn it — a fresh service-mgr cannot re-adopt
  orphaned services or the registry — and the machine needs a restart. Every error path must degrade
  gracefully, not panic.
- **Capability least-authority, bar one handle.** service-mgr holds `BIND_NAMESPACE` (own use
  + re-delegation to session-mgr, the view broker and the storage service); **not**
  `PHYSICAL_MEMORY`. **Its root handle carries `init`'s own rights** — `BIND` and `UNBIND`, over
  `/`, `/bin` and `/store` too — because it binds the servers (the maintainer's call, 2026-09-28:
  service-mgr is in init's trust tier). Bind with it only at a declaration's `endpoint`, and only
  once. Grant each service only the handles its declaration lists, attenuated. A service's
  `syscaps` are masked to service-mgr's own set (`child = parent & args`); most services get
  `[]`.
- **Bounded everything** — a service table sized by the declaration count, bounded
  restart attempts + backoff, bounded waits.

## What service-mgr owns vs. what init owns

service-mgr owns the **policy/declaration-driven** ecosystem: parsing declarations,
dependency-ordered startup, supervision, restart policy + backoff, RS registration,
lifecycle control channels. init keeps the **irreducible PID-1 roles**: the initial
handle set, critical-path bootstrap, reaping its own children, and the terminal
shutdown/reboot + emergency backstop — which service-mgr asks for over the **terminal
channel** (`TERMINAL_OP_EMERGENCY`) when a `critical` server does not come up at boot.
Litmus test: *expressible as a `service.toml` and supervised?* → service-mgr's. See the design doc's
"init / service-mgr boundary" section.

## Forbidden patterns

- `panic!()` / `unwrap()` outside provably-impossible cases (with a `// reason`).
- Granting a service more rights/caps than its declaration calls for.
- Letting a resource server self-register (service-mgr does the `sys_ns_bind`).
- Binding or handing out a server's own endpoint anywhere but the registry. The root and the
  sessions hold its route; bind the server itself there and its first restart strands every
  binding of the path.
- **One endpoint that reaches more than one server.** A route is handed to `desktop-shell`,
  which holds `BIND_NAMESPACE` and could bind it at any base: a route that routed on the suffix
  would reach `/auth-service/admin` from an application. One route, one place in the registry.
- A wait that stops answering resolves while it waits on something that could be waiting on
  service-mgr — a server starting, above all.
- Unbounded restart loops (respect `max_attempts` + backoff).
