# The browser, `nxweb`

**Status:** Built 2026-12-16 (Phase 9 Part E); pages' scripts run since 2026-12-17 (Part G).
`nxweb` ships in every image, in a package of its own with a launcher entry, *Web Browser*;
`check-web` holds it against a site the host serves.

`nxweb` is a port: a `std` program in `ports/nxweb`, built at `release-small` (15,974,256 bytes,
803 KB under the 16 MiB a spawn takes) beside `fetch`. It is a `libui` window around a Blitz
document ([`toolchain.md`](toolchain.md) § *Blitz*), with our network, input, clipboard and
navigation. What a person can do with it is its manual page's, `docs/manual/1/nxweb.md`; this is
how it is made.

## Its parts

| Crate | What it holds |
|---|---|
| `ports/nxweb` | The window and its loop, the browser (the page shown, navigation, history, frames), input, the network as Blitz asks it, the cache, forms' bodies, and its own pages |
| `ports/libpage` | Blitz as the ports configure it: the faces, the SIMD level, one `Painter`, a page rendered whole from files, and `file:` and `data:`; with its feature `scripts`, a page whose scripts run, its time limit, and a click and keys given as `nxweb` gives them. `blitz-render` takes it too |
| `third_party/blitz-vibey-script` | Blitz's script layer on Boa, vendored with changes of ours: the DOM, events, timers, `fetch()`, `document.cookie` and storage for a page's scripts |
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
  answer, and the compositor's events; then, if anything may have changed the page or a frame is
  due, one frame: Blitz's events dispatched, the document resolved, painted and presented. A ring
  sent after the channel was emptied waits at the next wait, so no answer waits for input.
- **The wait has a deadline** only while Blitz animates (16 ms after the last frame) or has a time
  to be woken at (`needs_wakeup_at`, a wheel gesture's end); once it has passed, a frame is due
  though nothing came (`Browser::needs_frame`).
- **The keyboard is the address field's or the page's**, whichever was clicked last; the window's
  own keys come first (`ports/nxweb/src/keys.rs`).

## The network

- **Each document has a provider of its own**, Blitz's `NetProvider`, which knows whether its page
  came from the network, and so must refuse it `file:`, and counts its fetches until each is
  answered.
- **Every request a provider is given ends in its handler's `bytes` or `error`, once**, under the
  URL Blitz asked, by which it finds the image waiting for an answer, whatever redirects led
  elsewhere. Blitz holds a page's layout until each stylesheet in its `<head>` is answered, so a
  handler dropped unanswered would hold it for good. `bytes` takes a status of 200 to 299; any
  other status, a refusal, a body past its limit and an abort are `error`s.
- **Six of a page's resources are fetched at once**, from one host or from all, on threads started
  as they are needed (`ports/nxweb/src/pool.rs`). The handler parses a stylesheet or decodes an
  image there, off the window's thread. **Only then is the fetch counted done and the window rung**:
  the handler's own ring comes before that count, and a window that took it would find the fetch
  still running and wait for nothing.
- **A navigation's fetch has a thread of its own**, so a page is never queued behind the resources
  of the one it replaces. The window takes its answer only if it is still the navigation under way.
- **An abort is asked between reads** of at most 64 KiB; a request whose document has gone is not
  started. **A thread blocked on a server that does not answer cannot be woken**, and gives up at
  its 30 s timeout, so a fetch stopped no longer counts: a thread is started in its place, eighteen
  more at most for each pool, and past that new work waits.
- **Stop** ends the navigation under way and leaves the page shown loading, as an answer would have
  found it; with none under way, it stops what the page has asked for so far, and what it asks for
  after is fetched. A page replaced has every fetch stopped.
- **Limits**: 16 MiB a body, so the seven fetches running hold 112 MiB of bodies at most, and a
  fetch stopped mid-body holds what it read until its read returns; an image measured from its
  header and refused past 16 megapixels (64 MiB decoded), where Blitz's decoder would take 512 MiB;
  32 MiB of cache, `GET`s with status 200 not marked `no-store`, and the `POST` answers the history
  keeps, the one used longest ago leaving first. What a page keeps in all is bounded only by the
  machine (per-process memory limits are deferred).
- **The cache's answers are reused by RFC 9111**: back and forward take one whatever its age (§ 6);
  anything else only while it is fresh by `max-age`, or `Expires` less `Date`, less `Age`, never
  under `no-cache`. There are no conditional requests, and no freshness is guessed: an answer that
  says none is fetched again.
- **`libhttps` follows redirects itself**, twenty at most for `nxweb`, so a redirect's `Set-Cookie`
  is kept and its body dropped unread. A 301, 302 or 303 turns a `POST` into a `GET`. A `Location`
  is read as RFC 3986 § 5.2 reads a reference, and the URL answered keeps the fragment asked for,
  or the one a redirect named (RFC 9110 § 10.2.2).
- **The jar** keeps cookies for the window's life by RFC 6265: a `Domain` refused unless it is the
  host or a parent with a dot inside it, one naming the host reaching its subdomains, a `Secure`
  cookie over HTTPS alone, 512 at most. There is no public-suffix list: a host of one label is
  taken for a suffix, so its `Domain` keeps a cookie to it.

## Navigation and the page shown

- **A navigation is a request**: a link or a form (Blitz's `NavigationProvider` queues it), the
  address field, back, forward or reload. A form's `POST` body is encoded by `nxweb` as its
  `enctype` says.
- **An answer becomes a page**: HTML as UTF-8; `text/plain` in a `pre`; an image in an `img`;
  anything else, and a failure, on a page of ours. A `file:` or `data:` answer is typed as one over
  HTTP would be: a `data:` URL's own type, a file's by its extension, text where none is known.
- **A history entry is made when its page is shown**, so Stop before the answer changes nothing. A
  `POST`'s answer is kept with its entry, the page of its failure where it failed: back, forward
  and reload show it again and send nothing.
- **A page settles** once none of its fetches ran before the frame's resolve or after it, Blitz
  holds nothing for it, and its scroll is put back (or its fragment scrolled to). `--report` says it
  then, with the pixels' FNV-1a hash and a hash for each band of 64 rows, and every new picture
  after: the lines `check-web` reads.

## Scripts

A page's scripts run in Blitz's script layer, `blitz-vibey-script`, on Boa, an interpreter, each
vendored with changes of ours (`third_party/*/PATCHES.md`). The toolbar's `JS` switch, held down
while they run, turns them off for the window; `--no-scripts` starts with them off. It builds again,
from the answer it has and asking nothing again, a page waiting for its scripts, or else the page
shown, its scroll kept; a navigation under way builds its page as the switch says when it comes.

- **A page waits for its scripts as its navigation.** Its external scripts are fetched after its
  HTML, as its other resources are, and the page before stays shown, the navigation pending, until
  they have come; Stop shows it without those not come, and Back or a link cancels it. Its scripts
  run in order at its first frame. A module's import is fetched while the window waits, no longer
  than the turn's time limit. A resize reaches a page waiting as it does the page shown.
- **A module comes from the page's own origin alone**, by `src` or an import, at every hop, as
  `fetch()` does; another is refused unsent. A browser fetches a module in CORS mode, without the
  person's cookies and only where the answer allows the page, and its parse errors and exports are
  the page's to read; `nxweb` does no CORS.
- **One time limit a turn of the loop**: 2 s (`libpage::LIMIT`), set once the turn has taken what
  came, a page built among it, which every entry into the page's scripts in it shares: the load, an
  event, a timer, a job, a `fetch()`'s answer, and a module's import fetched while the window waits.
  Past it the script running is stopped, a script error, and nothing more starts until the next
  turn, which comes at once while the scripts have work left. At the load, the scripts not yet run
  are not run, each a script error, and its `DOMContentLoaded` and `load` listeners do not run; a
  `once` listener skipped is kept. Boa reads the deadline every 1,024 calls and loop turns, and
  `regress` every 4,096 backtracks, then tries no later start; a built-in that runs long without
  calling back is not stopped.
- **Timers** are the loop's: its wait's deadline takes the next timer's, beside Blitz's own.
- **`fetch()`** reaches the page's own origin alone, at every hop, on the resource threads with the
  jar; another is refused unsent, as a refused CORS request is, and an answer the cache holds from
  another origin is refused too. One made before the load event holds the page from settling, one
  made after does not. `GET` and `HEAD` alone.
- **`document.cookie`** is the jar's, which keeps `HttpOnly` cookies from scripts: a script neither
  reads one, sets one, replaces or deletes one, nor pushes one out of a full jar.
- **`localStorage` and `sessionStorage`** are each origin's, held for the window's life as the jar
  is, 5 MiB an area and 16 MiB a window, the origin handed out longest ago let go past it.
- **An error from another origin's script**, the origin of the URL its answer came from after any
  redirect, reaches the page as `Script error.`; the log keeps it.
- **`<noscript>`** is hidden by a user-agent rule of `libpage`'s while scripts run.
- **The log**: the console's lines and each script error on standard error, as `nxweb: console:`
  and `nxweb: script:`, each cut at 200 characters; script errors on standard output too with
  `--report`.

What the layer lacks, a script a script inserts and `XMLHttpRequest` among them, is in
`deferred-decisions.md` § *Userspace*.

## Testing

- **On the host**, `cargo xtask test` runs `nxweb`'s tests with `libpage`'s and `libhttps`'s, against
  servers of their own: a page served is `libpage`'s render of the same files, pixel for pixel; a
  link through a redirect, a form posted once with its cookies, back, forward, reload and Stop are
  followed; every request is answered once; six at once and a navigation beside them; fetches stuck
  on a server that does not answer, stopped, hold up nothing; an image through a redirect, a
  fragment, a resize, a frame when one is due; the cache and its freshness, the jar, the keys, the
  forms and the history.
- **Scripts, on the host**: the script layer's own suite, with tests of ours of Boa's deadline,
  `fetch()`, cookies and storage; `libpage`'s scripted render; and `nxweb`'s, a scripted page held to
  the host's render of it, the switch, the wait for scripts, `fetch()`'s origin and a module's, an
  error muted by where its script came from, cookies, storage, timers and the limit.
- **In a gate**, `check-web` ([`qemu-integration-tests.md`](../conventions/qemu-integration-tests.md)).
- **Held by no test**: the window's loop itself, which builds for Nitrox alone (its rule for a frame
  is `Browser`'s, which is tested), and the clipboard between two programs.
