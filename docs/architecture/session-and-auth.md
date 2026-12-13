# Sessions and authentication

**Status:** implemented (Phase 3, "Auth + session-mgr" slice, 2026-07-20; last checked 2026-10-01,
when a password began to be remembered per session, terminal and view — the laptop polish's Part
A; before that 2026-09-30, when the installer session went and every session became ordinary — administration Part G.3 —
and the installer began writing an installed machine's user database — Part G.2;
before that 2026-09-28, when each session gained `/dev/services`, `service-mgr`'s table of services — administration Part
E.2b; earlier that day, when `service-mgr` began starting and binding `auth-service` — Part E.1a;
before that 2026-09-25, when `account` arrived — administration Part D.4; earlier that day, when the
view broker began fronting account operations — Part D.3; earlier that day, when it opened an admin
session of its own to judge a policy — Part D.2; earlier that day, when `auth-service` became the
user database's writer — administration Part D.1; earlier that day, when each session gained
`/storage` and `/dev/storage`, the storage service's session endpoint at the bases `/fs` and `/info`
— administration Part C.6; before that 2026-09-24, when each session gained `/dev/devices`, the
device manager's tables at the base `/info` — Part B.4; before that 2026-09-23, when each session
gained a view-broker session and `/dev/views` — Part A.4). **`/svc/auth` is real as of M7 Part C** —
the binding this document described before 2026-08-21, found then to have never existed and removed,
now exists. The paragraph under "Credential validation" is the current shape; the history is kept
because a doc that quietly starts being right again teaches nobody why it was wrong. The full path —
login → authenticate → per-user namespace → sandboxed user shell → home write — runs end to end.
Living document; describes the architecture, with the build sequence in the [implementation
plan](../planning/implementation-plan.md). What remains is deferred polish (roles, profile overlays,
session tokens, the real Phase-4 shell) — see Deferred.

This is how a human logs in and gets a running, *sandboxed* shell — the first time
Nitrox exercises its defining property end to end: **authority is constructed, not
assumed, and a sandbox is a namespace you were handed, not a set of permissions you
were denied.**

The user-visible outcome: log in, and get a shell whose namespace names exactly the
resources of that session — the user's home is writable, the system profile's
programs and the manual are readable, and nothing else (no block devices, no other home, no raw
filesystem root) is even *nameable*.

## No user model in the kernel

The kernel knows nothing of users, sessions, passwords, or login
(`docs/archive/os-design-v5.1.md`: "no UIDs, no GIDs, … no session IDs"). It provides
only mechanisms — handles ([`Rights`](handle-system.md)), ambient
[`SysCaps`](syscaps.md), and [namespaces](namespace-and-resource-servers.md). The
entire human-facing model is **policy in userspace**: who a principal is, what its
session contains, and what authority its processes hold are decided by userspace
supervisors composing those mechanisms.

## The cast

| Component | Role | Holds |
|---|---|---|
| **auth-service** | Credential oracle: "is this password right, and who is this?" — and, since administration Part D.1, the user DB's only writer (§ *The user database*) | the user DB, read at boot and replaced atomically on each write; **no** `BIND_NAMESPACE` |
| **session-mgr** | Session supervisor: login, per-user namespace construction, user-shell lifecycle | `BIND_NAMESPACE` (re-delegated from service-mgr); the endpoint handles it composes sessions from |
| **user shell** | The session leaf: the process the human actually drives | only what its session namespace + (empty) syscaps grant |
| **`libcrypto`** | Shared hand-rolled crypto (SHA-256 / HMAC / PBKDF2) | — (a pure library) |

Splitting auth-service from session-mgr is deliberate and matches v5.1's role table:
**credential validation** (who are you) is separate from **session lifecycle +
namespace construction** (what authority you get). The password database lives with
the oracle, never in the `BIND_NAMESPACE`-holding supervisor; the supervisor never
sees a plaintext password except to forward it once to the oracle.

## The authority chain

```
kernel ─spawns→ init (full SysCaps)
  init ─spawns, delegates BIND_NAMESPACE→ service-mgr
    service-mgr ─spawns→ auth-service        (no caps; a client channel, handed on — see below)
    service-mgr ─spawns, re-delegates BIND_NAMESPACE→ session-mgr
       │   (+ a channel to auth, + the fs-server & console endpoints to compose sessions)
       │
       ▼   on a successful login:
    session-mgr ─sys_ns_create + attenuated sys_ns_bind→ a fresh session namespace
    session-mgr ─spawns, empty SysCaps, SpawnArgs.namespace = session ns→ user shell
                                              │
                                              ▼
                        user shell writes /home/<user>/<file>   (fs-server RW)
```

Every arrow only ever *attenuates* authority. `BIND_NAMESPACE` is concentrated in the
three supervisors (init, service-mgr, session-mgr — the v5.1 concentration) and
reaches no leaf. The user shell holds **empty** syscaps and a namespace that names
only its session's resources, so it cannot *name* another user's home — there is nothing to deny.
`/dev/blk` is in no session's set: a program reaches a disk only through the view broker's
`disks` grant (administration Part G.3); see § the session namespace below.

This is the same supervisor-mediated shape used everywhere else in the system
([why-supervisor-registration](../rationale/why-supervisor-registration.md)): a leaf
never constructs its own authority; a supervisor holding the relevant capability
constructs it and hands down an attenuated view.

## Credential validation

auth-service is an ordinary userspace resource server that answers one question. It
holds the user DB and nothing else — no namespace-construction authority, no device
access. session-mgr reaches it over an rsproto channel. **Since administration Part D.1 it also
writes the DB**, on an admin session of its own (§ *The user database*); the oracle described
here is unchanged by that.

**That channel is resolved from a namespace, as of M7 Part C.** `service-mgr` starts
`auth-service`, the first server it starts, and binds `/svc/auth` to reach its forwarding
endpoint (administration Part E.1a; `init` did both before that); a supervisor resolves that
path and gets a session channel of its own, minted per caller — the same shape
`profile-server` serves `/bin` and the tty server serves `/dev/tty` with. `session-mgr` does
this at startup, and so does `desktop-session-mgr` — once, not per attempt: the oracle's
lifetime is the machine's.

**Bound by `service-mgr`, which starts it — again.** `service-mgr` spawned `auth-service` until
M7 Part C, and the resource-server protocol says the supervisor that starts a server registers
it — but a spawned process gets an inherited **LOOKUP-only** root, so it cannot bind into it. The
bind was written in `service-mgr` first and came back `FAIL`, which is how the constraint was
found rather than deduced, and `init` started and bound the oracle from then until
administration Part E.1a. Since then `init` hands `service-mgr` a root handle with its own
rights, and `service-mgr` starts and binds every server
([`service-manager.md`](service-manager.md) § *Servers, and the registry*).

**`auth-service` is `critical`**: if it does not come up at boot, `service-mgr` starts nothing
more and `init` starts the emergency shell — the backstop the oracle had when `init` started it.

**What this replaced, and why it had to go.** `auth-service` created **one** channel pair at
startup and transferred the client end in its `Meta::Ready`, which `service-mgr` couriered to
`session-mgr` positionally alongside the fs, profile and tty endpoints — one server, one
client, by construction. A second supervisor could not reach the oracle at all, which is what
made this Milestone 7's problem rather than a tidiness question.

**The binding is unscoped among the processes that hold the root namespace**, and that is
tracked — `TODO(svc-auth-ungated)` in
[`deferred-decisions.md`](../rationale/deferred-decisions.md). **Since administration Part D the
same set reaches what writes accounts**: `/svc/auth/admin`, the admin session that adds, removes
and sets the password of any account, and the view broker's `/svc/views/accounts/<id>` and
`/svc/views/policy/<id>`, which act as any open session's `accounts` or `views` grant without a
password. The broker is meant to be the admin session's one client, and that is a convention of
the trusted set rather than a property. It adds no authority: a root holder can already map
`/system/users` writable.

**That set does not include a user's shell**, and saying otherwise would contradict the whole
point of §Session construction below. A session gets a **constructed** namespace holding
`/home`, `/bin`, `/session/user`, `/dev/tty` and `/dev/console` and nothing else; a shell has no
root-namespace handle and cannot name `/svc/auth` at all. *Absence is the sandbox.* What can
reach the oracle is what is spawned with `namespace: 0` — init's children and `service-mgr`'s
declared services — which is exactly why `boot-probe` can test it.

The exchange is the `Auth` category of the resource-server protocol —
`Authenticate { username, password } → { AUTHENTICATED, principal, home } | DENIED` —
specified in [rsproto-auth-ops.md](../spec/rsproto-auth-ops.md). Auth is a
first-class rsproto category (not an opaque `Control` ioctl) precisely because it is
a stable, semantically-defined contract.

Design properties (the spec is normative):

- **The server stores only a one-way verifier**, never a password: a
  PBKDF2-HMAC-SHA256 derivation over a per-record salt + iteration count. It verifies
  a candidate with a constant-time comparison.
- **A denied credential is a normal reply, not an error** — the protocol worked; the
  answer was "no." Errors are reserved for malformed requests.
- **No enumeration oracle**: an unknown user and a wrong password are
  indistinguishable — same reply, equivalent work (a dummy verify for the unknown
  user).
- **No kernel identity leaks in**: the returned `principal` is a userspace string
  identity and `home` is a path; there is no UID.

### The password primitive

`libcrypto` is the shared, hand-rolled crypto behind this: SHA-256, HMAC-SHA256, and
PBKDF2-HMAC-SHA256, plus a constant-time compare — `#![no_std]`, no `alloc`,
`core`-only, no dependencies, following the `kernel/src/libkern/chacha.rs`
"hand-rolled crypto, no external crates" precedent
([libcrypto CLAUDE.md](../../userspace/libcrypto/CLAUDE.md)). Because it is pure
`core` it is the *same* code on two sides of a trust boundary: the on-target
auth-service verifies with it, and host tooling seeds the DB's verifiers with it, so
the two agree by construction rather than by convention.

PBKDF2 is the recognised standard, its iteration count is a stored, tunable cost, and
it has published test vectors — the only basis on which hand-rolled crypto is
trustworthy. The same primitive is intended to serve the future audit subsystem's
hash-chained tamper-evident records ("build the hash once").

### The user database

A credential store — one record per principal: a salt, an iteration count, the one-way
verifier, and the principal's home path. It is not user-facing configuration (so it is not
TOML), and it contains **no plaintext secret**: the stored verifier is one-way. The build seeds
the demo account from a build input, never committed to the source tree (the "no embedded
secrets" rule, `userspace/CLAUDE.md`). **An installed machine's comes from its installer**
(administration Part G.2): `nxinstall` asks for the first account on its terminal and writes the
file holding that one record, so the build's demo account stays on the live stick.

**`auth-service` writes it, and is its only writer on a running system** (administration Part
D.1). An admin session, opened by resolving `/svc/auth/admin`, answers `List`, `Add`, `Remove` and
`SetPassword` ([`rsproto-auth-ops.md`](../spec/rsproto-auth-ops.md) § *Administration*). Each write
replaces the file atomically: `/system/users.new`, synced, renamed over. A new password is salted
from the kernel's entropy source. **The format is `libusers`'**
(`userspace/libusers/`): the service, the build's seeder and, since Part D.4, `account`'s offline
mode all read and write the file through it, and it bounds the file at the 4 KiB the service loads
at boot. **The view broker holds one from Part D.2**, and asks it `List` when it judges a policy,
since an administrator must be an account that exists.

**Since Part D.3 the broker fronts every account operation for people**
([`rsproto-views-ops.md`](../spec/rsproto-views-ops.md)): `AddAccount`, `RemoveAccount` and
`SetPassword` on the `accounts` grant's `/dev/accounts`, and on any session's `/dev/views`,
`Accounts` — every account, its sessions, and who administers — and `ChangePassword`, the
person's own, proved with the current password under the session's delay. It checks what only it
knows before it asks `auth-service`: **a removal waits until the account has logged out, and must
leave an account that could administer**. It makes the home an add names, `/home/<name>`, with
the three folders of `libfs::HOME_FOLDERS`, and removes it only when asked. **`account`** is the
tool a person types for all of it (Part D.4, [`shell-language.md`](../spec/shell-language.md)
§10d): `account --list` and `account --password` from any session, the rest as
`with admin account …`.

## Session construction — subtree-scoped namespaces

The heart of the slice. On a successful login, session-mgr builds a **fresh
namespace** for the session (`sys_ns_create`) and binds into it exactly the view the
session should have (`sys_ns_bind`, each with attenuated rights):

| Bound path | Target | Rights |
|---|---|---|
| `/dev/console` | the console device node | READ (the shell's I/O) |
| `/home` | the fs-server endpoint, **scoped to the user's home subtree** | LOOKUP · READ · WRITE · MAP_READ · MAP_WRITE |
| `/bin` | the system profile endpoint | read-only (program names resolve) |
| `/system/manual` | the system profile endpoint, **scoped to `/manual`** | read-only: the pages `man` reads, each package's `manual/` |
| `/system/tls` | the system profile endpoint, **scoped to `/tls`** | read-only: the authorities `fetch` trusts beside Mozilla's, each package's `tls/` |
| `/system/fonts` | the fs-server endpoint, scoped to `/system/fonts`, **a graphical session only** | writable, as the root's one mount is (`TODO(writable-fonts)`) |
| `/dev/views` | the view broker's forwarding endpoint, **scoped to `/s/<session>`** | the session's identity to the broker — see below |
| `/dev/devices` | an **info-only** endpoint of the device manager's, scoped to `/info` | the machine's devices as typed tables, and nothing to take one with — see below |
| `/storage` | the storage service's **session** endpoint, scoped to `/fs` | every mounted filesystem, `/storage/<label>/…`, and nothing to mount with — see below |
| `/dev/storage` | the same endpoint, scoped to `/info` | the table of what each disk holds; since Phase 6 Part F a media session that ejects a removable disk's mount, and a watch pinged when the mounts change ([`storage.md`](storage.md) §8a) |
| `/dev/services` | `service-mgr`'s **session** endpoint for its services | the table of services, `all.tsm`, and nothing to start or stop one with — [`rsproto-services-ops.md`](../spec/rsproto-services-ops.md) |
| `/dev/net` | `netstack`'s **session** endpoint, through `service-mgr`'s route | sockets out, UDP on a port it picks, pings and names; **no listener**, which is the view broker's `net-listen` grant — [`rsproto-net-ops.md`](../spec/rsproto-net-ops.md) |
| `/dev/entropy` | the kernel generator's char node, resolved from the supervisor's root | READ: random bytes, in **every** namespace `libsession` builds, an application's too, and nothing else ([`entropy.md`](entropy.md)) |
| `/proc/cpus` | the kernel's snapshot of how many CPUs are online, resolved from the supervisor's root, an application's from the session's | MAP_READ and INSPECT: one decimal line, the count at the session's build, in **every** namespace `libsession` builds, an application's too; read by libos's `system::cpus` and the shell's `open`, and to be read by `std`'s `available_parallelism` |

The rest — `/applications`, `/dev/tty`, `/dev/clipboard`, `/dev/desktop`, `/dev/draw/new` and
`/session/user` — and which column binds each are in `libsession::build_namespace`'s `Members`
and [`session-mgr/CLAUDE.md`](../../userspace/session-mgr/CLAUDE.md).

Deliberately **absent**: other users' homes, admin resources, the raw filesystem root — and
`/dev/blk`, on every boot. *Absence is the sandbox* — this is Nitrox's "sandboxing by
namespace construction, not permission denial."

**No exception.** From Phase 5 Part H.1 until administration Part G.3 there was one: the live
image's third boot-menu entry passed `install` on the kernel command line, and a session built on
that boot was handed the machine's block devices, which `desktop-shell` passed on to the programs it
launched. **Now every session is built as above, on every entry**, and the installer runs as `with
admin nxinstall` (Part G): the view broker copies the caller's namespace and adds a profile's
grants, and the `disks` grant binds each device not in use, with its `info` snapshot, one at a time
— a supervisor cannot re-bind the `/dev/blk` kernel server. `check-live` asserts a live boot's
session finds no disk, and that nothing on the boot was handed one. The user shell is then spawned
with this namespace (`SpawnArgs.namespace`; the child receives a LOOKUP-only handle to it) and
**empty `SysCaps`** — a fully unprivileged leaf.

### Subtree scoping

A namespace binding resolves a path by longest-prefix match, yielding a covering
binding and the remaining **suffix**; for a resource-server target the suffix is
forwarded to the server ([namespace-and-resource-servers](namespace-and-resource-servers.md)).
A plain binding therefore exposes the server's *whole* tree from its root — too much
for a home directory.

**Subtree scoping** attaches a *base path* to a server binding: the server is asked
to resolve `base + suffix` instead of the bare suffix. session-mgr binds the
fs-server at the session's `/home` with base `/home/<user>`, so a lookup of
`/home/notes.txt` reaches the fs-server as `/home/<user>/notes.txt`, and nothing above
`/home/<user>` is nameable through that binding. This is v5.1's "subtree handle scoped
to `/home/alice`," and it is what makes the writable home a genuine sandbox boundary
rather than a naming convention.

Path components that could escape the subtree — `..`, `.`, empty segments — are
rejected at the resolution boundary, so a server always receives an already-safe path
under its base. The wire protocol is unchanged: the server still receives one
absolute path and resolves it, unaware a base was prepended. (The mechanism is a
property of the namespace object; see
[namespace-and-resource-servers](namespace-and-resource-servers.md).)

### The view broker's session

**Each login opens a session with the view broker, and the session's base is its identity**
(administration Part A.4). Before building the namespace, the supervisor — `session-mgr` or
`desktop-session-mgr`; both do — sends `OpenSession` for the principal it authenticated, over a
channel it resolved at `/svc/views/session`, and gets an id. **That channel is resolved again at a
login that has none, or whose broker has gone** (`libsession::open_views_session_from`), so a broker
that came up after the supervisor, or restarted, is reached at the next login; one that refuses is
not resolved again. It binds the broker's forwarding
endpoint at `/dev/views` with the subtree base `/s/<id>`, so every resolve of `/dev/views` from the
session reaches the broker with the suffix `s/<id>`, which no program in the session can change.
`desktop-shell` binds the same endpoint, at the same base, into every application namespace it
builds, so `with` works in a terminal it launched — and is the one exception: it holds the raw
endpoint and `BIND_NAMESPACE` to do that, so it could bind any base. It already holds the
whole-tree filesystem endpoint, so this trusts it with nothing new, but the graphical session's
identity rests on it.

**When the leader exits, the supervisor sends `CloseSession`.** The endpoint closing could not be
the signal: a program the broker started in a view still binds the session's `/dev/views`, so the
registration outlives the login. Ids are never reused — the same lingering program still holds the
old base. A boot without the broker builds sessions without `/dev/views`, and says so.

**A password is remembered per session, terminal and view, for five minutes** (2026-10-01, the
laptop polish's Part A). Because a serial login and a desktop login are separate sessions, a
password typed at one is never remembered at the other; because the terminal is part of the key,
a password typed in one window does not reach another window, or an application the desktop
launched — which holds `/dev/views` like everything in the session, and `/dev/tty`, but no
terminal on any window's backend: a resolve of `/dev/tty` lands on the console. The terminal
is the one `tty-server` names when the broker redeems the token `with` sent, never one the caller
claims ([`rsproto-views-ops.md`](../spec/rsproto-views-ops.md) § *Request*). `with --forget`, a
refused password and the session's end forget it.

### The device manager's tables

**Every session can read what devices the machine has; none can take one** (administration Part
B.4). `init` asks the device manager for an **info-only endpoint** — one on which it answers its
tables and nothing else, whatever suffix arrives — and couriers it down the same chain as the view
broker's. Both supervisors bind it at `/dev/devices` with the subtree base `/info`, and
`desktop-shell` binds it the same way into every application. A resolve of `/dev/devices` reaches
the manager as `info` — a directory of TSM1 tables, `all.tsm` and one per device — and
`/dev/devices/all.tsm` as `info/all.tsm`, so `list /dev/devices` and
`open /dev/devices/all.tsm | filter kind == "disk"` work with no device code in the shell
([`device-manager.md`](device-manager.md), [`rsproto-devices-ops.md`](../spec/rsproto-devices-ops.md)).

**The endpoint is the boundary, not the base.** The base alone keeps an ordinary session's
suffixes under `info`, but `desktop-shell` holds what is couriered and `BIND_NAMESPACE`, and could
bind it with no base: on the endpoint bound at `/svc/devices`, `block` is a subscription to every
disk. On the info-only one it is `NotFound`, however it is bound. The kernel's own `/dev/registry`
is not bound in a session at all. `test-interactive` asserts from a serial login that the tables
list and filter, and that `/dev/devices/block` and `/dev/registry` open nothing; `boot-probe`
sends `block` down an info-only endpoint directly. A boot without the manager builds sessions
without `/dev/devices`, and says so.

### The storage service's filesystems

**Every session reaches every mounted filesystem; none can mount one** (administration Part C.6).
Each supervisor is handed `service-mgr`'s route to a **session endpoint** of the service's, which
`service-mgr` resolves at `session-endpoint` each time the service comes up (administration Part
E.1b; each supervisor resolved `/svc/storage/session-endpoint` itself until then, and held an
endpoint that would have died with the service). It binds it twice: at `/storage` with the base
`/fs`, so `/storage/<label>/…` continues into that filesystem's own namespace, and at `/dev/storage`
with the base `/info`, so `/dev/storage/all.tsm` is the table of what each disk holds and where it
is mounted. `desktop-session-mgr` hands the endpoint to `desktop-shell` as its eighth extra, and the
shell binds it the same two ways into every application ([`storage.md`](storage.md)).

**The endpoint is the boundary, again.** On a session endpoint the service answers the filesystems
and the table — and since Phase 6 Part F a **media session**, which ejects a removable disk's mount
and nothing else, and a **watch** — and `admin-endpoint` is `NotFound` however it is bound, so the
shell, holding it with `BIND_NAMESPACE`, cannot mint the endpoint that mounts. Any session can eject
any stick: the service cannot tell sessions apart. Mounting is the view broker's
`storage` grant. `test-interactive` lists `/dev/storage` and filters its table from a serial login,
and asserts that `/storage` lists filesystems, not tables. `check-login` asserts both bindings in
the graphical session and in every application namespace. A boot without the service builds
sessions without `/storage`, and says so.

### Where the building-block endpoints come from

Constructing a namespace means binding *endpoint handles*, so the process that
composes per-user views must hold those handles. session-mgr receives them by
delegation: the fs-server forwarding endpoint (init holds it from the mount and hands
it down through service-mgr) and the console node. This is the "supervisors hold
resource-server endpoints and compose namespaces from them" model made concrete — the
counterpart, for namespace *construction*, of the supervisor-mediated *registration*
every resource server already relies on.

## The user shell

The process the human drives. In the introducing slice it is an explicit
**throwaway** — the real shell arrives in Phase 4 — whose only job is to demonstrate
that the constructed session works: it runs in the session namespace, writes to and
reads back a file under `/home`, and cannot reach anything outside its namespace (a
lookup of `/dev/blk` simply fails — the name is not bound). It is intentionally
minimal and disposable.

The interactive entry point of a healthy system is session-mgr's `login:` prompt on
the console; `eshell` reverts to what its name means — the **emergency** shell a
supervisor drops to on a critical-path failure — no longer the normal console.

## Deferred

- Roles / role-to-capability mapping beyond a single principal. (*The privilege broker this line
  also deferred — v5.1's "escalation is handle acquisition," not a state change — is built: the view
  broker, administration Part A, 2026-09-23.*)
- Per-user **profile overlays** (a user profile layered over the system profile) —
  designed in [profiles-and-namespace-projection](profiles-and-namespace-projection.md);
  a session binds the system `/bin` only.
- Session **tokens** and multi-session bookkeeping; logout / switch-user. **Concurrent logins
  are no longer deferred and no longer "one console, one session at a time"** — M7 Part D
  built the graphical column, and `session-mgr` and `desktop-session-mgr` each authenticate
  and run a session unaware of the other. Neither arbitrates and there is no registry, which
  is what keeps serial the recovery path by construction; `cargo xtask check-login` logs in
  on both in one boot and requires that neither session ended while the other started. The
  accepted cost is that the same user may be logged in twice with two namespaces
  ([graphical-session.md](graphical-session.md) §6.2).
- User *creation* and password *change* for **people**: `auth-service` writes the database since
  administration Part D.1, the broker fronts it since Part D.3, and `account` is what a person
  types since Part D.4. Persisted per-user state beyond the home directory stays deferred.
- The real user shell (Phase 4).

## References

- `docs/archive/os-design-v5.1.md` §§ Session Manager / Authentication Service,
  "Capability Bootstrap", "Policy vs. Mechanism," boot step 14.
- [rsproto-auth-ops](../spec/rsproto-auth-ops.md) — the `Authenticate` wire contract.
- [syscaps](syscaps.md) — `BIND_NAMESPACE` delegation, `child = parent & args`.
- [namespace-and-resource-servers](namespace-and-resource-servers.md) — binding +
  suffix forwarding, extended here with subtree scoping.
- [service-manager](service-manager.md) — the supervisor that spawns this slice's
  processes and re-delegates `BIND_NAMESPACE`.
- [profiles-and-namespace-projection](profiles-and-namespace-projection.md) — the
  `/bin` projection and the deferred per-user overlay.
- [process-spawn-args](../spec/process-spawn-args.md) — `SpawnArgs.namespace` +
  `.syscaps`.
