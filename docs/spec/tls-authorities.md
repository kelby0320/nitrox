# Nitrox: Added TLS authorities (`/system/tls`)

**Status: normative for what is built (2026-12-13), Phase 8 Part E.2.** Read by `libhttps`
(`ports/libhttps/src/trust.rs`), so by both [`fetch`](../../ports/fetch) and `nxweb` at each start;
see [`fetch(1)`](../manual/1/fetch.md) and
[`phase-8-networking.md`](../planning/phase-8-networking.md) § *Part E*.

## Where they live

**`/system/tls`, the system profile's projection of its packages' `tls/` files**, as
`/system/manual` is of their `manual/` files ([`profiles-and-namespace-projection.md`](../architecture/profiles-and-namespace-projection.md)):
read-only, in every session's and application's namespace. A name two packages carry is the first
package's, in the profile's order. **A machine's own authority comes in a package**; a release
image's packages carry none, so its `/system/tls` is empty.

They are added to Mozilla's root authorities, which `libhttps` carries as `webpki-root-certs`, never
in their place.

## A file

**Each file named `*.pem`** is read, in name order; others are passed over.

- **Every block is a PEM `CERTIFICATE`**, between `-----BEGIN CERTIFICATE-----` and
  `-----END CERTIFICATE-----` lines, its base64 a DER X.509 certificate.
- **Every certificate is an authority**: one rustls can take as a trust anchor, **whose basic
  constraints say it is a CA**, and whose key usage, if it has one, includes signing certificates.
  rustls takes any certificate as an anchor, and its key would then sign for every name: a server's
  own certificate, added, is refused.
- **Text outside the blocks** is passed over.

**A file is read whole or not at all**: one holding a block of another kind (a key, say), a block
of a kind PEM does not name, a block cut off, a certificate that is no authority, or no
certificate, is named on stderr, and none of it is trusted. The other files still are.

```
-----BEGIN CERTIFICATE-----
MIIBszCCAVmgAwIBAgIU...
-----END CERTIFICATE-----
```
