# Program notes

The ELF notes a Nitrox program carries, which say what kind of program it is before it runs.

**Status:** Pre-stabilization. One note so far, `stdio`, which every program `std` links carries
since Phase 7 Part B.3 (2026-12-03). The shell is to read it at launch (Phase 7 Part E); nothing
reads it yet but `cargo xtask ports`, which requires it of every port.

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

A program without a `stdio` note speaks the typed stream, as every native program does.
