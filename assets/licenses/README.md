# Licences of the crates the image carries

Each directory holds the licence files of one crates.io crate that a program in the image links,
copied verbatim from the crate's published package at the version its lockfile pins:
`userspace/Cargo.lock`, or for `rg` the lockfile ripgrep publishes. The image build stages them on
the root filesystem at `/system/licenses/<crate>/`, beside the project's own `LICENSE` at
`/system/licenses/nitrox/`, since each licence asks that a copy of the software carry it. A crate
offered under a choice of licences ships every text it publishes.

| Crate | Version | Licence |
|---|---|---|
| `ab_glyph` | 0.2.32 | Apache-2.0 |
| `ab_glyph_rasterizer` | 0.1.10 | Apache-2.0 |
| `adler2` | 2.0.1 | 0BSD OR MIT OR Apache-2.0 |
| `bitflags` | 1.3.2 | MIT/Apache-2.0 |
| `byteorder` | 1.5.1 | Unlicense OR MIT |
| `cfg-if` | 1.0.5 | MIT OR Apache-2.0 |
| `core_maths` | 0.1.1 | MIT |
| `hash32` | 0.3.1 | MIT OR Apache-2.0 |
| `heapless` | 0.9.4 | MIT OR Apache-2.0 |
| `libm` | 0.2.16 | MIT |
| `managed` | 0.8.0 | 0BSD |
| `miniz_oxide` | 0.9.1 | MIT OR Zlib OR Apache-2.0 |
| `owned_ttf_parser` | 0.25.1 | Apache-2.0 |
| `smoltcp` | 0.14.0 | 0BSD; vendored in `third_party/smoltcp/`, with our fixes |
| `stable_deref_trait` | 1.2.1 | MIT OR Apache-2.0 |
| `ttf-parser` | 0.25.1 | MIT OR Apache-2.0 |

`rg`, ripgrep built unmodified (`tools/xtask/src/ports/ripgrep.rs`), links these, which its
build holds to its `cargo tree` for our target; its lockfile names more, for other systems:

| Crate | Version | Licence |
|---|---|---|
| `aho-corasick` | 1.1.5 | Unlicense OR MIT |
| `anyhow` | 1.0.104 | MIT OR Apache-2.0 |
| `bstr` | 1.14.0 | MIT OR Apache-2.0 |
| `cfg-if` | 1.0.5 | MIT OR Apache-2.0 |
| `core_detect` | 1.0.0 | MIT/Apache-2.0 |
| `crossbeam-deque` | 0.8.8 | MIT OR Apache-2.0 |
| `crossbeam-epoch` | 0.9.21 | MIT OR Apache-2.0 |
| `crossbeam-utils` | 0.8.23 | MIT OR Apache-2.0 |
| `encoding_rs` | 0.8.44 | (Apache-2.0 OR MIT) AND BSD-3-Clause |
| `encoding_rs_io` | 0.1.8 | MIT OR Apache-2.0 |
| `globset` | 0.4.22 | Unlicense OR MIT |
| `grep` | 0.4.2 | Unlicense OR MIT |
| `grep-cli` | 0.1.13 | Unlicense OR MIT |
| `grep-matcher` | 0.1.10 | Unlicense OR MIT |
| `grep-printer` | 0.3.2 | Unlicense OR MIT |
| `grep-regex` | 0.1.15 | Unlicense OR MIT |
| `grep-searcher` | 0.1.18 | Unlicense OR MIT |
| `ignore` | 0.4.35 | Unlicense OR MIT |
| `itoa` | 1.0.19 | MIT OR Apache-2.0 |
| `lexopt` | 0.3.2 | MIT |
| `log` | 0.4.35 | MIT OR Apache-2.0 |
| `memchr` | 2.8.3 | Unlicense OR MIT |
| `memmap2` | 0.9.12 | MIT OR Apache-2.0 |
| `multiversion_no_op` | 1.0.0 | Apache-2.0 OR MIT |
| `regex-automata` | 0.4.19 | MIT OR Apache-2.0 |
| `regex-syntax` | 0.8.12 | MIT OR Apache-2.0 |
| `ripgrep` | 16.0.0 | Unlicense OR MIT |
| `same-file` | 1.0.6 | Unlicense/MIT |
| `scopeguard` | 1.2.0 | MIT OR Apache-2.0 |
| `serde` | 1.0.229 | MIT OR Apache-2.0 |
| `serde_core` | 1.0.229 | MIT OR Apache-2.0 |
| `serde_json` | 1.0.154 | MIT OR Apache-2.0 |
| `simdutf8` | 0.1.5 | MIT OR Apache-2.0 |
| `termcolor` | 1.4.1 | Unlicense OR MIT |
| `textwrap` | 0.16.4 | MIT |
| `walkdir` | 2.5.1 | Unlicense/MIT |
| `zmij` | 1.0.23 | MIT |

**The lockfile is the list**, and `ripgrep::CRATES` for `rg`. A crate vendored in `third_party/`
counts once the lockfile names it, though it names no source for it. `cargo xtask test` fails when
either names a crate from a registry with no directory here, or a directory here names a crate
neither does, and the image build fails the same way. A new dependency's texts come from its package
(`~/.cargo/registry/src/*/<crate>-<version>/`): its `LICENSE*`, `COPYING*` and any `NOTICE`.

**The ports' crates**, `ports::CRATES` (`tools/xtask/src/ports/crates.rs`), keep theirs here too,
which `cargo xtask licences` copies from each crate's package, or from its directory in
`third_party/` where it is vendored. A crate shipped at two versions whose texts differ keeps each
version's, its version after each file's name, as `rand` and `rand_core` do: one version's alone
could leave out a notice the other's licence asks be kept. A crate that publishes no licence file,
which `cargo xtask licences` lists, takes its texts from its repository at the commit its package
names, as Boa's crates take Boa's.

The fonts keep their licences beside them in [`assets/fonts`](../fonts), and the bootloader's
travels from its release tarball to the ESP, at `/boot/limine/LICENSE`.
