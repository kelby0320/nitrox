# lines — bytes in, a table of their lines out

## Synopsis

```
lines
```

## Description

`lines` reads bytes on its stdin and writes their lines, one row a line, as each line comes: the
newline taken off, or a carriage return and newline, as `open` takes them off a file's lines, and
anything not UTF-8 replaced by `�`. A line longer than a megabyte is cut into lines that long.

A program built with Rust's `std`, ported from elsewhere, writes bytes, as `rg` does; every other
program in `/bin` but `text` reads and writes tables. **The shell places `lines` for you** after a
program that writes bytes, where a table is read, so a pipeline mixing the two kinds works as typed:

```
rg -l Synopsis /system/manual | count    # rg writes bytes: the shell places lines before count
```

`lines` is in `/bin` like any program, and its stdin says it reads bytes, so typing it yourself
adds nothing more:

```
rg -l Synopsis /system/manual | lines | sort line
```

## Options

- `--help`: show the usage and exit.
- `--version`: show the version and exit.

`lines` takes no other option and no operand.

## Output

`Table<{line: String}>`, marked as text, so the shell shows it as lines.

## Exit status

0 when its input was read to its end and every line written, or when whatever reads its output
went away, or when it was asked to stop. 1 when stdin could not be read or the write failed. 2 for
an option it does not know, an operand, or no stdout.

## See also

`rg(1)`, `text(1)`, `shell(7)`
