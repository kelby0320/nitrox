# text — a table in, text out

## Synopsis

```
text
```

## Description

`text` reads a table on its stdin and writes it as text: a table of text, or of one column, a line
a row as each row comes; any other table aligned under its header, as the shell shows it, once the
whole table has come. Nothing is coloured. A structured error in the table is said on stderr.

A program built with Rust's `std`, ported from elsewhere, reads bytes, as `rg` does; every other
program in `/bin` but `lines` reads and writes tables. **The shell places `text` for you** before a
program that reads bytes, where a table is written, so a pipeline mixing the two kinds works as
typed:

```
list /system/manual | rg -F .1.md -    # rg reads bytes: the shell places text before it
```

`text` is in `/bin` like any program, and its stdout says it writes bytes: at the prompt, what it
writes is shown as it is.

```
list /system | text
```

## Options

- `--help`: show the usage and exit.
- `--version`: show the version and exit.

`text` takes no other option and no operand.

## Output

Text, a line a row. A table whose stream ended before its end is shown as far as it came.

## Exit status

0 when its input was read to its end and written, or when whatever reads its output went away, or
when it was asked to stop. 1 when stdin could not be read or is not a table, when the table ended
before its end, or when the write failed. 2 for an option it does not know, an operand, or no
stdout.

## See also

`lines(1)`, `rg(1)`, `shell(7)`
