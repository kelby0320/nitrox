# rsproto — Views operations (`0x0Exx`)

**Status: normative for what is built (2026-10-01; the request's token and `Forget` with the
laptop polish's Part A).** Every op below is implemented in
`userspace/view-broker/` and encoded by `userspace/librsproto/src/views.rs`; the client half —
`Request`, `Password`, `List` and `Decide` — is `userspace/libviews/`, which `with`, `account` and
`desktop-shell` share (Part F.3). Written with
administration Part A.3; the policy endpoint, `Show` and `Install` since Part D.2; the accounts
endpoint, its three ops, `Accounts` and `ChangePassword` since Part D.3. See
[`administration.md`](../planning/administration.md) § *Part A in detail* for the design and why
each piece is shaped as it is.

## The shape

The **view broker** runs a program in a *view* — its caller's namespace plus a profile's grants —
when [`/system/views.toml`](views-toml-schema.md) says the caller may. It is spawned by
`service-mgr`, which binds `/svc/views` in the root namespace to reach its forwarding endpoint,
through `service-mgr`'s registry (administration Part E.1a; `init` did both until then).

**Identity is the path a channel was resolved through.** Nothing a client sends names a
principal.

| Role | Resolved as | Suffix the broker sees | Speaks |
|---|---|---|---|
| forwarding endpoint | `/svc/views`, bound by `service-mgr`; by a login supervisor at `/dev/views` in each session, with the subtree base `/s/<session>` | — | `Namespace::Resolve` |
| supervisor channel | `/svc/views/session`, from the root namespace | `session` | `OpenSession`, `CloseSession` |
| client channel | `/dev/views`, from inside a session | `s/<session>` | `Request`, `Password`, `Stop`, `List`, `Decide`, `Check`, `Accounts`, `ChangePassword`; receives `Exited` |
| policy channel | `/dev/policy`, from inside a view with the `views` grant, which the broker binds there with the base `/policy/<session>` | `policy/<session>` | `Show`, `Install` |
| accounts channel | `/dev/accounts`, from inside a view with the `accounts` grant, bound the same way with the base `/accounts/<session>` | `accounts/<session>` | `AddAccount`, `RemoveAccount`, `SetPassword` |

A session id is decimal, non-zero, with no leading zero; any other suffix is `NotFound`, as is the
base of a session that is not open. **Ids increase and are never reused within a boot** — a program
that ignored its session's end still holds a namespace with that base in it. **A policy or
accounts channel's identity is the session whose view bound it**: what it does is audited as that
session's principal.

**A resolve the broker has no room for is `WouldBlock`.** It waits on every channel in one wait
set of `MAX_WAIT_HANDLES`, and **counts a client channel as two slots from the moment it is let
in** — the channel, and the life channel of the program it may start (`view_broker::slots`) — so a
client it admits can always start its program with its exit heard. A policy or accounts channel
starts nothing, and counts as one.

**Only `Request` carries handles.** Any handle sent with another op is closed unread.

**The boundary.** Anything holding the unscoped root namespace can resolve `/svc/views/session`,
`/svc/views/s/<id>`, `/svc/views/policy/<id>` and `/svc/views/accounts/<id>`, and so act as any
session, installing a policy and administering accounts included — the same boundary `/svc/auth`
has (`TODO(svc-auth-ungated)`), and the same fix. A program in a session cannot: its namespace is
built, and binds only its own base. **One process in a session can**: `desktop-shell`, the
graphical session's leader, holds the raw forwarding endpoint and `BIND_NAMESPACE` so that it can
bind `/dev/views` into the applications it launches, and could bind any base. That adds no one to
the trusted set — it already holds the whole-tree filesystem endpoint — but the graphical
session's identity rests on it ([`graphical-session.md`](../architecture/graphical-session.md) §3).

## Operations

All bodies are little-endian. Outcome replies share one layout:

| Offset | Size | Field |
|---|---|---|
| 0 | 1 | kind: `0` Started, `1` NeedPassword, `2` Denied |
| 1 | 1 | retry: for Denied, `1` if another `Password` on this request will be heard; else `0` |
| 2 | 2 | reason length |
| 4 | n | reason, UTF-8, for a person to read |

### `OpenSession` (`0x0E00`) — supervisor

Request: the principal's name (1–64 bytes, UTF-8). Reply: the new session id, 8 bytes.
Sent by a login supervisor after it has authenticated someone.

### `CloseSession` (`0x0E01`) — supervisor

Request: a session id, 8 bytes. Reply: empty.
The broker asks every program it started for the session to stop (`sys_process_terminate` — a
request), unbinds their grants, closes the session's policy and accounts channels, and answers
nothing further under the session's bases. Closing a session that is not open is not an error.
**Every binding a grant made goes**, the broker's own `/dev/log` snapshot included, while a
`/dev/log` the caller already had stays. A program that ignores the request, and every process
sharing its namespace, then resolves nothing new through any of them. **A copy of the view is
beyond the broker's reach**: one made with `sys_ns_create(from)` — a `with` run inside the view
makes one — keeps every binding it was made with, until its processes exit (`TODO(forcible-kill)`).

### `Request` (`0x0E02`) — client

Run a program in a view. Request body:

| Field | Encoding |
|---|---|
| handles | 1 byte: bit 0 stdin, bit 1 stdout, bit 2 stderr, bit 3 terminal; bit 4, shown, carries no handle: the program's stdout is shown on a terminal as it comes, as the caller's was, and its setup message says so (`pipeline-stdio.md`) |
| view | u16 length + bytes |
| program | u16 length + bytes — a bare name |
| argc | u16 |
| each argument | u16 length + bytes |
| env | u32 length + a TSM1 `Record` ([typed-stream-format](typed-stream-format.md)), opaque to the codec |
| token | **optional**: a byte, `16`, then a `Tty::Token` ([`rsproto-tty-ops.md`](rsproto-tty-ops.md)); absent when the caller has none. Any other length is refused |

**The token is how a password is remembered** (the laptop polish's Part A). When the rule asks for
a password, the broker redeems the token with `tty-server`, over a terminal it resolves itself, to
learn which terminal the request came from — never from the caller, whose terminal handle could be
a channel it serves. A password that succeeds is remembered for that **session, terminal and
view, for five minutes**, and a later request matching all three is `Started` without asking; the
audit says `allowed, within the grace period`. A password refused to a request forgets every
window of the session, as do `Forget` and the session's end; a wrong current password to
`ChangePassword` does not. No token, one that names nothing, or a redeem that does not answer:
the request is asked, as before.

Transferred handles, in order: **a namespace** (always), then each stream whose bit is set, then
the terminal. A count that disagrees with the bits is refused. **The namespace is the one the view
is built from**, and its sender chooses it: `with` sends a copy of its own, from `sys_ns_create(from)`,
since the one a process is spawned with cannot be transferred; `desktop-shell`'s Restart and Shut
down send an application's, which it built, so the view does not reach the window manager the
session's does (Part F.3).

Reply: an outcome — `NeedPassword` when the rule asks for one, `Started`, or `Denied` with the
policy's reason. On `Started`:

- the broker has **copied the namespace again** and built the view in the copy, so the caller holds
  no handle to it;
- it has bound the profile's grants there, **each endpoint grant in place of what the copy had
  at its path**: a view made from inside a view binds them already, and the caller's binding is
  not the broker's. So is the kernel's log, a snapshot taken as this view is made; the clock keeps
  the caller's, the same node;
- it has resolved `/bin/<program>` in **its own** namespace — a caller can prune what it sent, and a
  name must not fall through to a shorter binding;
- it has spawned the program in the view with no syscaps beyond the profile's, and a setup message
  carrying the arguments, the streams, the terminal, and the environment with `view` set to the
  view's name.

A channel carries one request.

### `Password` (`0x0E03`) — client

Request: the password's bytes. Reply: `Started`, or `Denied` with `retry` set while the request
has failures left. **A right password is not the decision**. The policy is read and decided again
then, since a password can come long after its request. The program starts only if the policy
still allows it with the same grants. Otherwise the reply is `Denied`, without `retry`, with the
reason: the rule gone, or the view's grants changed, and the person asks again. **The broker holds the check** until the session's delay from its last failure
has passed — on whichever request that failure was, **and whenever the check arrived**: passwords
waiting on several requests are checked oldest first, one at a time, and a failure holds the rest
(`view_broker::pacing::Held`). So a session makes at most one guess per delay however many
requests it opens — `ChangePassword`'s current password included, which is held in the same
queue. Each request is capped at three failures. See
[`administration.md`](../planning/administration.md) § *The shape* for why the delay is the
session's and the cap the request's.

### `Exited` (`0x0E04`) — broker → client

**Unsolicited, `request_id` 0.** Body: the exit code (i32) and a crashed flag (1 byte), 5 bytes.
Sent when the program exits, **after the view's grants are unbound**. A process the program started
on its own namespace outlives it, and then resolves nothing new through them; one started on a
copy keeps them, as at `CloseSession`.

The code is matched to the program by **which program's life channel closed** — a handle the
program never learns of, moved to it at spawn with no rights, so no copy outlives it while no grant
gives a program `BIND_NAMESPACE`, the one way to keep a handle that has none — and taken from the
notification queue in arrival order: exact about *which*, and able to swap two codes only if two of
the broker's programs exit in one wake (`TODO(child-exit-attribution)`). **The close can come
first.** A process's handles
are closed before its `ChildExited` is queued, so the broker holds a closed life until its code
arrives, and does not wait on it meanwhile (`view_broker::exits`).

### `Stop` (`0x0E05`) — client

Request: empty. Reply: empty. Asks the program to exit — what `with` sends when its shell asks
*it* to. A client channel that closes while its program runs is treated the same way.

### `List` (`0x0E06`) — client

Request: empty. Reply: a u16 row count, then per row: view (u16 length + bytes), the programs
(u16 length + bytes — `*`, or names separated by spaces), and a password flag (1 byte). What the
session's principal may use, one row per view a rule lets them use, in the policy's order. A policy
that does not read is an error reply (`InvalidArgument`).

**The reply is cut at 2 KiB**, at the first row that does not fit, and says nothing of it. A
client must not read a decision off it — the PR #346 review found that a `power` row past the cut
read as "no rule". `Decide` is the question to ask.

### `Forget` (`0x0E10`) — client

**Forget every password the session has remembered**, every terminal's (`with --forget`). Empty
request and reply; audited as `view: <principal> — remembered passwords forgotten`. Forgetting
more than one terminal's is the safe direction, and it needs no token.

### `Decide` (`0x0E0F`) — client

**What a `Request` for a program in a view would be answered, running nothing** (Part F.3, PR
#346 review). Request body: the view (u16 length + bytes), then the program (u16 length + bytes),
with nothing after. Reply: an outcome — `Started` if it would start with no password,
`NeedPassword`, or `Denied` with the reason a `Request` would give; a body that does not read is
`Denied`, "the question does not read". It takes no handle, starts nothing, and is not audited:
it tells the session what its `List` already does. `desktop-shell` asks it before closing a window
for a Restart or a Shut down. The `Request` that follows still decides: the policy can change in
between.

### `Check` (`0x0E07`) — client

Request: a policy's text. Reply: `Started` if it reads and leaves an administrator — **an account
that exists** and could use `views` for every program
([`views-toml-schema.md`](views-toml-schema.md) § *Administrators, and the guard*); `Denied` with
the reason otherwise. Installs nothing, so it needs no grant.

**Which accounts exist is asked of `auth-service`**: the broker holds an admin session of its own
at `/svc/auth/admin`, opened on first need, and sends it `List`
([`rsproto-auth-ops.md`](rsproto-auth-ops.md) § *Administration*). If that cannot be asked or
does not answer within five seconds, the policy is refused — a policy cannot be said to leave an
administrator when nobody knows who exists — and the session is dropped, so the next judgement
opens a new one.

### `Show` (`0x0E08`) — policy channel

Request: empty. Reply: the text of `/system/views.toml`, at most `POLICY_MAX` bytes (3584 — one
message's body, with room for its header). A longer file is `TooLarge`; one that cannot be read is
`NotFound`. **Only a policy channel answers it**: on a client channel it is `Unsupported`, because
a session's namespace does not hold `/system` and the policy is not every session's to read.

### `Install` (`0x0E09`) — policy channel

Request: a policy's text, at most `POLICY_MAX` bytes. Reply: `Started` once it is installed;
`Denied`, with `retry` 0 and the reason, otherwise. It is judged as `Check` judges it, by the same
account list and the same definition, and then **replaced atomically**: written to
`/system/views.toml.new`, synced, and renamed over `/system/views.toml`. The broker reads the file
for every request, so the next one is decided by the new policy. Every install, and every refusal
with its reason, is written to the audit log as the session's principal.

### `Accounts` (`0x0E0A`) — client

Request: empty. Reply: a u16 row count, then per account, in the user database's order: its name
(u8 length + bytes), its home (u8 length + bytes), how many sessions it has open (u16), and
whether it could administer under the policy as it stands (1 byte) — `0` for every account when
the policy does not read. **Anyone may ask**, as a Unix `passwd` and `group` file are anyone's to
read. An error reply (`IoError`) when `auth-service` cannot list them.

### `ChangePassword` (`0x0E0B`) — client

Request: the current password and the new one, laid out as `Auth::Add`'s name and password
(u16 length, u16 length, then each), **accounted for exactly**. Reply: `Started`, or `Denied` with
`retry` 0 and the reason. The new password is checked against the rules at once — 1 to 128 bytes —
and then **the request is held**, as a `Password` is, until the session's delay from its last
failure has passed. The current password is checked as the session's principal's, and a wrong one
is a failure like any other: it holds the session's next check, whichever op it is, and leaves the
session's remembered passwords as they are. On success the broker sends `auth-service`
`SetPassword` for the principal. Only on an idle client channel.

### `AddAccount` (`0x0E0C`) — accounts channel

Request: a name and a password, laid out as `Auth::Add`'s. Reply: `Started` with what was done,
or `Denied` with `retry` 0 and the reason. In order:

1. The name and the password are checked against `libusers`' rules. A refused name is not echoed
   back, and reaches no path and no log line.
2. An account of that name is refused.
3. **The home**, `/home/<name>`, is made, with the three folders of `libfs::HOME_FOLDERS`. A home
   already there — one a removal kept — is adopted, and the answer says so.
4. `auth-service` adds the record. **An answer other than success is settled by the account list,
   asked again** (`view_broker::accounts::settled`): one that never came may be an add
   `auth-service` still carries out. A home made in step 3 is removed again only if the account
   is not there; if the list cannot be had either, the home is kept and the answer says whether
   the add happened cannot be said.

### `RemoveAccount` (`0x0E0D`) — accounts channel

Request: a flags byte — bit 0, remove the home too; no other bit is defined — then the name.
Reply: `Started` with what was done, or `Denied` with `retry` 0 and the reason. **The guards**,
in the order they are said (`view_broker::accounts::refuse_removal`):

- no account has that name;
- **it is logged in** — a session the broker opened for it is still open;
- the policy does not read, so whether an administrator would remain cannot be said;
- **no account left could administer** ([`views-toml-schema.md`](views-toml-schema.md)
  § *Administrators, and the guard*).

Then `auth-service` removes the record, settled as an add's is when the answer is not success,
and the home goes only if asked and only once the account is known gone. A home that could not be
removed is said in the `Started` reason: the account is gone either way.

### `SetPassword` (`0x0E0E`) — accounts channel

Request: a name and a password, as `AddAccount`'s. Reply: `Started` or `Denied`. Sets the
account's password with no current one to prove: holding the accounts channel is the proof.

**Every account write is recorded twice**: the broker's audit log names who asked, what was done
or the guard that refused it, and `auth-service` logs each write by account name. Neither logs a
password.

## References

- [`views-toml-schema.md`](views-toml-schema.md) — the policy file
- [`rsproto-auth-ops.md`](rsproto-auth-ops.md) — the `List` the broker judges a policy with
- [`rsproto-wire-format.md`](rsproto-wire-format.md) — framing, request ids, error replies
- [`rsproto-namespace-ops.md`](rsproto-namespace-ops.md) — how a resolve mints a channel
- [`pipeline-stdio.md`](pipeline-stdio.md) — the setup message the program receives
