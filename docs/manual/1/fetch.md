# fetch — fetch a page over HTTPS or HTTP

## Synopsis

```
fetch [-q] [--timeout SECONDS] URL
fetch [-q] [--timeout SECONDS] -o FILE URL
fetch [-q] [--timeout SECONDS] -O URL
```

## Description

`fetch` asks for URL with a `GET` and writes the body it is answered with to stdout, as bytes, or
to a file. It speaks HTTPS through rustls, TLS 1.3 and 1.2, and plain HTTP. **A URL with no scheme
is fetched over HTTPS**, never over plain HTTP unless `http://` is written: anyone on the path
could refuse HTTPS to make a fetch fall back. A scheme is what comes before the first `://`, if it
is letters, digits, `+`, `-` and `.`: `example.com/?next=https://x/` names none. Redirects are
followed, ten at most.

```
fetch example.com
fetch -O https://example.com/notes.txt
fetch -o page.html example.com
fetch example.com | lines
```

**A fetch gives up on any step that makes no progress for 30 seconds**, or `--timeout`'s: a name
that is not answered, a connection not made, a read or a write that waits. Nothing limits the
whole fetch, so a large body on a slow link is fetched whole as long as it keeps coming.

**A body cut short is a failure**, whatever ends it: one whose length the server gave, chunked, or
one only the server's close ends, which must close as TLS says, or as a clean close over HTTP.

With `-o` or `-O`, the body is written beside FILE, to `FILE.fetching`, and renamed over FILE once
whole and on the disk, so a failed fetch leaves FILE as it was. `fetch` makes `FILE.fetching`
itself: one already there is someone's, so `fetch` refuses, and leaves it and FILE as they were.
Once FILE is written, `fetch` says how many bytes it holds, on stderr, unless `-q`.

## Options

- **`-o, --output FILE`**: write the body to FILE, replacing it once whole.
- **`-O, --remote-name`**: write it to the file the URL names, in the working directory: the last
  part of its path, its `%` escapes decoded, or `index.html` for a path ending in `/`. It is the
  URL asked for that names it, never one a redirect leads to, so the server cannot choose the
  name. A name that would leave the working directory, or that holds a control character, is
  refused, and nothing fetched.
- **`-q, --quiet`**: say nothing of a body written whole. A refusal is still said.
- **`--timeout SECONDS`**: give up on a step that makes no progress for SECONDS, a whole number
  from 1 to 86,400, a day; 30 unless given.
- **`--help`**, **`--version`**: say so on stdout, and fetch nothing. Like every program here,
  `fetch` answers them only on a command line it can read: beside an unknown flag, or one missing
  its value, they are refused with it.

Short flags gather, as `-qO`, and `--` ends the flags. A flag that takes a value may also be
written `--timeout=5`. `-o` and `-O` are curl's: wget's `-O FILE` is `-o FILE` here.

## Whom it trusts

**Mozilla's root authorities**, compiled into `fetch`, and **every `.pem` file in `/system/tls`**,
each a list of PEM `CERTIFICATE` blocks, one an authority. `/system/tls` is the system profile's:
each package may carry `tls/` files, which every session reads and none may write. A release
image's packages carry none.

A file holding a block of another kind, or a certificate that is no authority, is named on stderr,
and none of it is trusted: an authority's basic constraints say it is a CA, and its key usage, if
it has one, includes signing certificates. A certificate refused because no trusted authority
signed it is said with what was trusted.

## Here, for now

- Only `GET`, with no body sent and no headers chosen.
- No proxy, whatever the environment names; no cookies, no compression asked for.
- TLS needs a CPU with AES, PCLMULQDQ, BMI1, BMI2, ADX, AVX and AVX2; on one without them `fetch`
  says which it lacks, and fetches nothing.

## Exit status

0 when the whole body was written, or `--help` or `--version` answered; 2 for a command line
`fetch` cannot read, said with a pointer to `--help`; 1 on any other failure, said on stderr by its
kind: a name with no address, a connection refused, a timeout, a status of 400 or more with its
code, a body cut short, or a certificate refused, with rustls's reason.

## See also

`connect(1)`, `lookup(1)`, `net(1)`, `lines(1)`
