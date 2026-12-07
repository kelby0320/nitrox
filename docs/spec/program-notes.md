# Program notes

The ELF notes a Nitrox program carries, which say what kind of program it is before it runs.

**Status:** Pre-stabilization. One note so far, `stdio`, which every program `std` links carries
since Phase 7 Part B.3 (2026-12-03), the shell's two adapters since Part E (2026-12-04), each
saying which one stream is bytes, and `with` since Part F.5 (2026-12-07). `nxsh` reads it at launch
(`libstream::notes`), and `with` reads its program's; `cargo xtask ports` requires it of every
port.

## Where they are

In the program's `PT_NOTE` segment, which the target's link script makes of every `.note` and
`.note.*` section (`userspace-build.md`). The kernel's loader ignores the segment. A program with no
notes carries the header empty. Each note is laid out as ELF's are:

| Offset | Size | Field |
|---|---|---|
| 0 | 4 | `namesz`: the owner's length, its terminating NUL included |
| 4 | 4 | `descsz`: the description's length |
| 8 | 4 | `type`, the owner's to define |
| 12 | `namesz`, padded to 4 | the owner's name |
| then | `descsz`, padded to 4 | the description |

All little-endian. A reader walks the notes in order and skips one it does not know, by its sizes.

## Nitrox's notes

The owner is `Nitrox` (`namesz` 7).

| Type | Name | Description | Who writes it |
|---|---|---|---|
| `1` | `stdio` | `bytes`: the program's stdin, stdout and stderr carry raw bytes, not the typed stream (`typed-stream-format.md`) a native program speaks | `std`'s platform layer, in every program it links (`tools/std/library/std/src/sys/pal/nitrox/start.rs`) |
| `1` | `stdio` | `bytes-in`: its stdin carries bytes, its stdout and stderr the typed stream | `lines`, which wraps bytes as a table of lines |
| `1` | `stdio` | `bytes-out`: its stdout carries bytes, its stdin and stderr the typed stream | `text`, which renders a stream as text |
| `1` | `stdio` | `as-program`: its streams are those of the program its second argument names, `/bin/NAME`, a bare name, where its first is no option: as `with` reads its arguments, only a word beginning `--` is one. Typed where there is no second argument, the first is an option, or there is no such program | `with`, which hands its streams to the program it runs in a view |

**A stream no `stdio` note names speaks the typed stream**, as every native program's does. A
description not listed here says nothing, and a program carrying two `stdio` notes has the bytes
each names. **The program an `as-program` stage names is read once**: one whose own note says
`as-program` is taken as typed, not followed, and one whose notes cannot be read is refused.

**Where a reader finds the note**: the program headers the ELF header names, which can lie past the
first 256 bytes the shell reads to decide what runs (`HEAD_LEN`), and each `PT_NOTE` among them, at
the offset it names. `nxsh` reads at most 64 program headers and 4,096 bytes of a note segment, and
refuses a program with more: a program whose headers name a note it cannot read does not run.
