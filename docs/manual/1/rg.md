# rg — ripgrep: search files for lines that match a pattern

## Synopsis

```
rg [OPTION...] PATTERN [PATH...]
rg [OPTION...] PATTERN -
```

## Description

`rg` is ripgrep 16.0.0, built from its published source for Nitrox with Rust's `std` and one
change, to its walk on several threads, which found nothing in a directory on a system neither Unix
nor Windows. It searches each PATH, a directory and everything under it, for lines that match
PATTERN, a regular expression, and prints them. A directory is searched on several threads, one a
processor up to twelve.

```
rg -c Synopsis /system/manual
rg -i "table" /system/manual/lines.1.md
```

`rg` reads and writes bytes, not tables. At the prompt what it writes is shown as it is, and **the
shell places `text` and `lines` for you** where it meets a program that writes or reads tables:

```
rg -l Synopsis /system/manual | count
list /system/manual | rg -F .1.md -
```

## Here, for now

- **A pipe into `rg` needs `-`.** With no PATH it searches the working directory, as it cannot tell
  a pipe from a terminal here.
- `--one-file-system` fails: there is no device number to compare.
- A hyperlink has no host name, as there is none to ask for.
- Files are read, never mapped, so `--mmap` changes nothing.
- Nothing is coloured unless `--color always` is given, as the session sets no `TERM`.

## Options

`rg -h` lists them briefly and `rg --help` in full; ripgrep's own documentation describes each.

## Exit status

0 when a line matched, or when it was asked to stop; 1 when none did, which the shell reports as a
failed pipeline, as it does any status but 0; 2 on an error.

## See also

`lines(1)`, `text(1)`, `shell(7)`
