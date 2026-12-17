# The browser, `nxweb`

**Status:** Built 2026-12-16 (Phase 9 Part E). `nxweb` ships in every image, in a package of its
own with a launcher entry, *Web Browser*; `check-web` holds it against a site the host serves.
Scripts are not run (Part G, a stretch).

`nxweb` is a port: a `std` program in `ports/nxweb`, built at `release-small` (10.8 MB) beside
`fetch`. It is a `libui` window around a Blitz document ([`toolchain.md`](toolchain.md) § *Blitz*),
with our network, input, clipboard and navigation. What a person can do with it is its manual
page's, `docs/manual/1/nxweb.md`; this is how it is made.

## Its parts

| Crate | What it holds |
|---|---|
| `ports/nxweb` | The window and its loop, the browser (the page shown, navigation, history, frames), input, the network as Blitz asks it, the cache, forms' bodies, and its own pages |
| `ports/libpage` | Blitz as the ports configure it: the faces, the SIMD level, one `Painter`, a page rendered whole from files, and `file:` and `data:`. `blitz-render` takes it too |
| `ports/libhttps` | `fetch`'s client, below `fetch` and `nxweb`: `ureq` on rustls and graviola, the trust, the words for a failure, redirects followed here, a body read to a limit, and the cookie jar |

**A helper with two consumers belongs below both** (`userspace/CLAUDE.md` § *Crate layering*):
`libpage` and `libhttps` are that rule applied to the ports. A page `nxweb` shows and the host's
render of it in `check-web` are painted by the same `Painter`.

## The window and its loop

- **The window draws its own frame**, as `nxterm`'s does: a title bar, a toolbar (back, forward,
  reload or stop while loading, the address field), the page as a `libui` custom node, and `libui`'s
  scrollbar beside it. The page is painted into RGBA by `libpage`'s `Painter` at the pinned level
  and copied into the frame as `XRGB8888`; its rectangle is the damage when it changes.
- **The loop waits on two handles**: the compositor's channel, and a channel of its own of depth
  one, which the fetching threads and Blitz's callbacks ring with an empty message. A full ring is
  one already waiting; any other refusal is let go.
- **Each turn takes every ring first**, then the navigations a page asked for, a navigation's
  answer, and the compositor's events; then, if anything may have changed the page, one frame:
  Blitz's events dispatched, the document resolved, painted and presented. A ring sent after the
  channel was emptied waits at the next wait, so no answer waits for input.
- **The wait has a deadline** only while Blitz animates (16 ms) or has a time to be woken at
  (`needs_wakeup_at`).
- **The keyboard is the address field's or the page's**, whichever was clicked last; the window's
  own keys come first (`ports/nxweb/src/keys.rs`).

## The network

- **Each document has a provider of its own**, Blitz's `NetProvider`, which knows whether its page
  came from the network, and so must refuse it `file:`, and counts its fetches until each is
  answered.
- **Every request a provider is given ends in its handler's `bytes` or `error`, once.** Blitz holds a
  page's layout until each stylesheet in its `<head>` is answered, so a handler dropped unanswered
  would hold it for good. `bytes` takes a status of 200 to 299; any other status, a refusal, a body
  past its limit and an abort are `error`s.
- **Six threads fetch a page's resources**, so at most six at once, from one host or from all. The
  handler parses a stylesheet or decodes an image there, off the window's thread. **Only then is the
  fetch counted done and the window rung**: the handler's own ring comes before that count, and a
  window that took it would find the fetch still running and wait for nothing.
- **A navigation's fetch has a thread of its own**, so a page is never queued behind the resources
  of the one it replaces. The window takes its answer only if it is still the navigation under way.
- **An abort is asked between reads** of at most 64 KiB; a request whose document has gone is not
  started.
- **Limits**: 16 MiB a body, so the seven threads hold 112 MiB of bodies at most; an image measured
  from its header and refused past 16 megapixels (64 MiB decoded), where Blitz's decoder would take
  512 MiB; 32 MiB of cache, `GET`s with status 200 not marked `no-store`, and the `POST` answers the
  history keeps, the one used longest ago leaving first. What a page keeps in all is bounded only by
  the machine (per-process memory limits are deferred).
- **`libhttps` follows redirects itself**, twenty at most for `nxweb`, so a redirect's `Set-Cookie`
  is kept and its body dropped unread. A 301, 302 or 303 turns a `POST` into a `GET`.
- **The jar** keeps cookies for the window's life by RFC 6265: a `Domain` refused unless it is the
  host or a parent with a dot inside it, a `Secure` cookie over HTTPS alone, 512 at most. There is
  no public-suffix list.

## Navigation and the page shown

- **A navigation is a request**: a link or a form (Blitz's `NavigationProvider` queues it), the
  address field, back, forward or reload. A form's `POST` body is encoded by `nxweb` as its
  `enctype` says.
- **An answer becomes a page**: HTML as UTF-8; `text/plain` in a `pre`; an image in an `img`;
  anything else, and a failure, on a page of ours.
- **A history entry is made when its page is built**, so Stop before the answer changes nothing. A
  `POST`'s answer is kept with its entry: back, forward and reload show it again and send nothing.
- **A page settles** once none of its fetches ran before the frame's resolve or after it, Blitz
  holds nothing for it, and its scroll is put back (or its fragment scrolled to). `--report` says it
  then, with the pixels' FNV-1a hash and a hash for each band of 64 rows, and every new picture
  after: the lines `check-web` reads.

## Testing

- **On the host**, `cargo xtask test` runs `nxweb`'s tests with `libpage`'s and `libhttps`'s, against
  servers of their own: a page served is `libpage`'s render of the same files, pixel for pixel; a
  link through a redirect, a form posted once with its cookies, back, forward, reload and Stop are
  followed; every request is answered once; six at once and a navigation beside them; the cache,
  the jar, the keys, the forms and the history.
- **In a gate**, `check-web` ([`qemu-integration-tests.md`](../conventions/qemu-integration-tests.md)).
- **Held by no test**: a resize laying the page out again, and the clipboard between two programs.
