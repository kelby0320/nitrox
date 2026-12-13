# fetch — fetch a page over HTTPS or HTTP

## Synopsis

```
fetch URL
fetch -o FILE URL
```

## Description

`fetch` asks for URL with a `GET` and writes the body it is answered with to stdout, as bytes, or
to FILE. It speaks HTTPS through rustls, TLS 1.3 and 1.2, and plain HTTP. Redirects are followed,
ten at most, and the whole fetch is held to 30 seconds.

```
fetch https://example.com/
fetch -o page.html https://example.com/
fetch https://example.com/ | lines
```

**A body cut short is a failure**, whatever ends it: one whose length the server gave, chunked, or
one only the server's close ends, which must close as TLS says, or as a clean close over HTTP.

With `-o`, the body is written beside FILE, to `FILE.fetching`, and renamed over FILE once whole
and on the disk, so a failed fetch leaves FILE as it was. `fetch` makes `FILE.fetching` itself: one
already there is someone's, so `fetch` refuses, and leaves it and FILE as they were.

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

0 when the whole body was written; 1 on any failure, said on stderr by its kind: a name with no
address, a connection refused, a timeout, a status of 400 or more with its code, a body cut short,
or a certificate refused, with rustls's reason.

## See also

`connect(1)`, `lookup(1)`, `net(1)`, `lines(1)`
