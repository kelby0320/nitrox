# Resource Server Protocol — Input operations

The `Input` category (`op = 0x0Axx`) of the resource-server protocol
([rsproto-wire-format.md](rsproto-wire-format.md)). This is how merged input reaches a
privileged consumer. **The compositor is the consumer**; in test-harness builds `input-testclient`
is a second, and a hotkey daemon or VT switcher could be one later.

**Status:** Pre-stabilization. Introduced with display-arm Milestone 3 Part B
(`docs/planning/display-arm-plan.md`). `Events` is defined, and `Lights` since Phase 6 Part B.5 —
the first message a consumer sends. Hotkey registration and device enumeration would extend this
category; neither is scheduled. The design is
[`input-subsystem.md`](../architecture/input-subsystem.md).

## Where it sits

The `input-server` is a **userspace resource server bound at `/dev/input/new`**. It reads
every keyboard and mouse — the i8042's two and every USB keyboard and mouse, up to eight — **as
the input class's one owner**: it subscribes to `/svc/devices/input`, and the device manager hands
it each device's node ([rsproto-devices-ops.md](rsproto-devices-ops.md)), refusing a second
subscriber while it holds them. It merges their streams and forwards the result.

**Authority is the binding**, as everywhere else:

| Path | Held by | What it authorises |
|---|---|---|
| `/dev/input/raw/<n>` | the root namespace, and nothing on the input path resolves it | reading one device unfiltered |
| `/svc/devices/input` | the `input-server`, the class's one owner | being handed every keyboard and mouse as a node |
| `/dev/input/new` | the compositor, and `input-testclient` in test-harness builds | receiving merged input for the whole machine, and setting every keyboard's lights |
| *(nothing)* | ordinary clients | input arrives only via their Surface session |

That the raw nodes and the subscription reach nothing but the server is a **constraint on the
supervisor**, not a consequence of this protocol — see `input-subsystem.md` §5, which records the
same gap in `tty-server`'s precedent.

## How a consumer obtains a stream

Resolving **`/dev/input/new`** mints a channel pair: the server keeps its end and hands the
consumer end back as the resolve's answer (`OBJECT_KIND_CHANNEL`). Events then arrive on that
channel.

The **directory-session** pattern, the same one `/dev/draw/new`, `/dev/tty` and
`/log/<principal>` use. The forwarded resolve is the introduction; the channel is the
conversation — and because a connection *is* a channel, the server can serve different
consumers different streams, which is what makes a filtered or blocked input stream for a
sandboxed compositor a construction rather than a feature.

## Operations

### `Events` (`0x0A00`)

**Server → consumer. No reply.** The body is a whole number of 16-byte `InputEvent` records,
back to back; a body that is not a multiple of 16 is malformed.

### The `InputEvent` record

One record, unchanged from the kernel driver to the consumer — there is no translation step
anywhere on this path. Mirrored in `kernel/src/libkern/input.rs` and
`userspace/libkern/src/abi.rs`, both carrying layout asserts, and the constants below are
compared across the boundary by `cargo xtask abi-sync-check`.

| Offset | Size | Type | Field |
|---|---|---|---|
| 0 | 2 | `u16` | `kind` — event class |
| 2 | 2 | `u16` | `code` — code within the class |
| 4 | 4 | **`i32`** | `value` — **signed**; a delta may be negative |
| 8 | 8 | `u64` | `time_ns` — kernel monotonic time **at the interrupt**, not at delivery |

All fields little-endian. The numbering is Linux's `evdev`, deliberately:

| `kind` | Meaning | `code` | `value` |
|---|---|---|---|
| `0x00` `EV_SYN` | group separator | `0` `SYN_REPORT`, `3` `SYN_DROPPED` | **whole records** lost, for `SYN_DROPPED` — the same unit whichever producer sent it, and never counting relative motion, which is carried forward instead (see [Loss](#loss)) |
| `0x01` `EV_KEY` | key or button | a keycode, or `0x110+` for buttons | `0` release, `1` press, `2` repeat |
| `0x02` `EV_REL` | relative axis | `0x00` `REL_X`, `0x01` `REL_Y`, `0x08` `REL_WHEEL` | signed delta |
| `0x03` `EV_ABS` | absolute axis | reserved | device-space position |

**`REL_Y` is positive-down**, matching screen coordinates — the PS/2 wire reports positive-up
and the driver negates, so exactly one place knows.

**`REL_WHEEL` is positive-down too**, toward the user, and this is where the numbering stops
following Linux: Linux's `REL_WHEEL` is positive-*up*. The **codes** are Linux's and stay
Linux's; the sign is the screen's, for the same reason `REL_Y`'s is — one place knows, and
nothing above the driver needs a sign of its own to add a wheel delta to a scroll offset. The
PS/2 wire is already positive-down here, so unlike `REL_Y` nothing negates it. Landed with the
wheel itself (M14 Part I, 2026-09-09); the constant was defined and unconsumed for a month
before that, documented with Linux's convention and never exercised.

**Buttons are keys.** `BTN_LEFT`/`BTN_RIGHT`/`BTN_MIDDLE` (`0x110`–`0x112`) are `EV_KEY`
codes, because a button has the same down/up/held state machine as a key and a separate class
would duplicate it.

**Extensibility lives in the enums, never the layout.** A touchscreen is `EV_ABS` codes that
do not exist yet; a dial is an `EV_REL` code. The struct does not change, so no future device
breaks the wire.

**Batches never split a `SYN` group.** A logical event (a diagonal mouse move is `REL_X`,
`REL_Y`, `SYN`) is always delivered whole, so a consumer accumulating until `SYN_REPORT`
never has to carry state across messages.

**A group's transitions, its keys and its buttons, are in order**, and the order carries meaning:
Shift and then `a` in one report is `A`, and a consumer keeps it. **Where a group's motion stands
among them carries none**, though a driver writes a report's buttons before its motion. One report
says what moved since the last and what is pressed now, so a consumer applies the motion first: a
press or a release is where the report's motion ends.

**A message carries at most 65 of a wakeup's records** — two devices' worth, so a keyboard and a
mouse always fit one — plus, when one is owed, the loss marker and recovered motion group of
[Loss](#loss) in front of them. A wakeup that harvested more, from more devices, is forwarded as
consecutive messages, in order, each ending on a group boundary.

### `Lights` (`0x0A01`)

**Consumer → server. No reply.** Phase 6 Part B.5. The body is one byte, the keyboard lights the
consumer wants on, in HID's order — the byte a write to a keyboard's raw node carries
([io-operation.md](io-operation.md)):

| Bit | Constant | Light |
|---|---|---|
| 0 | `LIGHT_NUM` (`0x01`) | Num Lock |
| 1 | `LIGHT_CAPS` (`0x02`) | Caps Lock |
| 2 | `LIGHT_SCROLL` (`0x04`) | Scroll Lock — which nothing sets, Scroll Lock not being a lock here |

Mirrored in `kernel/src/libkern/input.rs` and `userspace/libkern/src/abi.rs`, and compared by
`abi-sync-check`.

The server writes the byte to **every keyboard it reads, and to each that arrives later**; until a
consumer has sent one, a keyboard keeps whatever its driver set. A body of another length or with
another bit is ignored, as is any other message from a consumer, each with a line in the log. The
write is fire-and-forget: the server waits for no keyboard's answer, so one that never answers
costs a line in the kernel's log rather than a stalled input stream.

**The consumer says it because the consumer holds the locks.** Caps Lock and Num Lock are state of
`libinput`'s interpreter, which runs in the compositor; the server holds no key state at all, and
the kernel decodes a key without knowing what it does. The compositor sends the lights when it
connects — Num Lock is on from the start — and after any input pass that changed its locks.

**One consumer should send it.** Two would each set every keyboard to their own locks, and the
lights would follow whichever spoke last. The compositor is the only one that does.

## Ordering

**Events are ordered within a batch, not globally.**

Each time the server wakes it drains whatever every device has ready, sorts that set by
`time_ns` — the kernel's stamp taken *at the interrupt* — and forwards it. Events already
forwarded are never reordered. **A tie goes to the device in the lower slot** — the one that
arrived first, until a departure frees a slot for a later one — which for the i8042 is the
keyboard: arbitrary, but the same on every run.

This is deliberately weaker than "the server decides the order", and the difference matters:

- **What it guarantees.** A click and a keystroke that happen close together are both
  buffered by the time the server wakes, so they arrive in the order they physically
  happened. That is the case merging exists for — shift-click, and any modifier held across
  a button press.
- **What it does not.** If the mouse's event reaches the server a wakeup later than the
  keyboard's, it is forwarded later, even if its `time_ns` is older.

A global order is unobtainable without holding every event until the slowest device has
spoken, which would add latency to every keystroke to fix an ordering nobody observes.
Consumers that genuinely need a total order over a long window have `time_ns` and can sort.

## Loss

**A consumer that falls behind keeps its movement and is told about the rest.**

Channels are finite (sixteen messages to a consumer), and input is high-rate; a consumer that
stops reading will eventually have nowhere to put the next batch. When a send fails, the server
takes the batch back and splits it:

- **Relative axes** (`REL_X`, `REL_Y`, `REL_WHEEL`) are **summed and carried forward**, then
  re-emitted as one group in front of the next batch that does go out, stamped with the time it
  is sent. Nothing is lost, so nothing is announced about them.
- **Everything else** — keys, buttons, and an upstream `SYN_DROPPED`'s own count — is added to a
  running total, and the next batch that goes out is preceded by an `EV_SYN`/`SYN_DROPPED`
  carrying that total.

The unit is load-bearing: a consumer cannot tell which producer sent a given `SYN_DROPPED`,
so the kernel's per-device ring and the server must count the same thing. Both count whole
records. Counting batches here would have made one field mean two things and left a stalled
consumer under-reporting by the batch size.

**Why the split, in the past tense since 2026-08-26.** This section used to say the server
discards the whole batch, on the reasoning that "a slow consumer degrades to a resynchronising
one". That holds for state a consumer can re-derive — which keys are down, which buttons are
held — and does not hold for a relative axis, where **the delta is the state**. A consumer told
"three records went missing" can reset its modifiers; nothing tells it how far the mouse moved
while it was not listening, and no later event ever will. The compositor's cursor drifted
permanently from the host pointer by exactly the motion discarded while it was repainting, and
the visible symptom was a screen edge that could no longer be reached.

Summing deferred deltas is lossless rather than approximate: addition is what the consumer was
going to do with them, and doing it one layer earlier changes only where the sum is taken. What
is not preserved is the *timing* within a deferred run — the movement arrives as one group
carrying its total, so a consumer that measures velocity sees one fast sample rather than
several slow ones. That is a deliberate trade against losing the distance entirely.

Deferred motion is flushed on the next wakeup, and within `5 ms` if nothing else happens: it is
movement the user has already made, and holding it until the next event would leave a cursor
short of the mouse until the mouse was moved again.

It follows that input still needs no back-pressure design — a consumer that falls behind is
caught up rather than stalling the server — and that this is still *not* the resolution of the
Surface protocol's back-pressure question (`deferred-decisions.md`): a dropped `Release` is
unrecoverable because nothing tells the client its buffer is free again, whereas a deferred
delta is recoverable because the server still holds it.

## See also

- [`input-subsystem.md`](../architecture/input-subsystem.md) — the design: why a server, why this
  record, where each concern lives.
- [`rsproto-wire-format.md`](rsproto-wire-format.md) — the envelope every category shares.
- [`rsproto-surface-ops.md`](rsproto-surface-ops.md) — the Surface category, whose
  directory-session shape this follows.
- [`io-operation.md`](io-operation.md) — how the server reads the raw nodes, including the
  record-stream rules those nodes follow.
