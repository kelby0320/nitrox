# nxweb — browse the web in a window

## Synopsis

```
nxweb [URL]
nxweb [--simd avx2|sse4.2] [--report] [--no-scripts] [URL]
```

## Description

`nxweb` opens a window showing a web page: its title bar, a toolbar of back, forward and reload,
the address field and a `JS` switch, and the page, with a scrollbar beside it. It draws pages with
Blitz, an HTML and CSS engine, on the CPU. With no URL it opens `about:blank`, the address field
holding the keyboard.
The desktop's Applications menu calls it *Web Browser*.

```
nxweb example.com
nxweb https://en.wikipedia.org/wiki/Operating_system
```

**A URL with no scheme is fetched over HTTPS**, as `fetch` takes one. `about:blank`, `data:` and
`file:` URLs are taken as typed. A `file:` URL names a path in `nxweb`'s namespace, and a page from
the network may not open one.

**The page is laid out again** whenever the window is resized, and scrolled by the wheel, the
scrollbar, and the keys below while no field in the page holds the keyboard. A page's own scroll
boxes scroll with the wheel before the page does.

**Links, forms, back, forward and reload** work as in any browser. A form is sent as its `method`
and `enctype` say. Going back or forward to a form's answer shows it again without sending the form
again, and so does reloading it, even where the answer failed. A link to a `#name` in a page
scrolls to it.

**A page's scripts run** while the toolbar's `JS` switch is held down, as it is when `nxweb` opens.
A press switches them off for the window, or on again, and shows the page again without fetching
it; a page coming is shown as the switch says. A page whose scripts it names have not come yet
waits for them, the page before still shown; Stop shows it without them.

**A page's scripts have 2 seconds at a time**, shared by everything they run in that time, so no
script holds the window: past them, the script running is stopped and the rest wait a moment. While
a page loads, its scripts not yet run when the 2 seconds pass are not run at all, nor what waits
for its load, so a page whose scripts take longer to load may be shown unfinished.

What a page's scripts may do is narrower than in other browsers:
- **`fetch()` reaches the page's own site alone**, the same scheme, host and port, its redirects
  too; a site that would let another read it is refused all the same. `GET` and `HEAD` alone.
- **A module script comes from the page's own site alone**, as `fetch()` does; one from another
  site, a library on a CDN among them, is not run.
- **`document.cookie`** reads and sets the window's cookies, but never one marked `HttpOnly`.
- **`localStorage` and `sessionStorage`** last while the window is open, as its cookies do, 5 MiB
  each for a site and 16 MiB for every site together.
- **There is no `XMLHttpRequest`**, a script a script adds is not run, and a script cannot go to
  another page by `location` or the history.

What a script logs, and each error a script makes, is said on stderr.

## Keys

- **Alt+Left**, **Alt+Right**: back, forward.
- **F5**, **Ctrl+R**: reload, fetching the page and what it names anew.
- **Escape**: stop the page coming, leaving the one shown as it was; with none coming, stop what
  the page shown is fetching. Or, while the address is being edited, put it back.
- **Ctrl+L**: the keyboard to the address field. **Enter** there opens what was typed.
- **Ctrl+W**: close the window.
- **The arrows**, **Page Up**, **Page Down**, **Space**, **Shift+Space**, **Home**, **End**:
  scroll, while no field in the page holds the keyboard.
- **Ctrl+C**, **Ctrl+V**: copy what is selected, and paste into a field, through `/dev/clipboard`.

## The network

`nxweb` fetches as `fetch` does: TLS 1.3 and 1.2, trusting Mozilla's root authorities and every
authority in `/system/tls` (`fetch(1)` says how), and giving up on a step that makes no progress for
30 seconds. It also:

- **follows twenty redirects at most**;
- **offers gzip**, and undoes it;
- **keeps cookies while the window is open**, never on the disk. A cookie set for a domain is sent
  to the hosts under it; there is no list of public suffixes, so a site could set one for all of
  `co.uk`;
- **keeps the pages and resources it fetched, 32 MiB at most**. Back and forward show what was
  kept, however old. Anything else reuses an answer only while its `Cache-Control: max-age` or
  `Expires` says it is fresh, never under `no-cache`; one that says neither is fetched again. A
  reload takes nothing from them;
- **fetches six of a page's resources at once at most**, and a page beside them. A fetch stopped
  while it waits on a server that does not answer holds its thread until it gives up, so another
  takes its place, up to eighteen more.

What a fetch refuses, a name with no address, a certificate refused, a timeout, is said on a page of
its own. A server's own page for a status of 400 or more is shown.

## Here, for now

- **Scripts are run by an interpreter**, and the page's DOM is a small one: a page whose scripts
  need more than it has shows what it can, often its form for a browser without scripts.
  Wikipedia's scripts decide so, and its *Appearance* menu is missing.
- **Pages in UTF-8**: a page in another character set is read as UTF-8.
- **No downloads**: an answer that is not a page, text or an image is said so on a page.
- **A body larger than 16 MiB**, and an image of more than 16 million pixels, are refused.
- **Text typed is US ASCII**, as the keyboard map's is; **the cursor is always the arrow**; there is
  no zoom, no tabs and no bookmarks.
- **A form's file field** cannot be filled in.

## Options

- **`--simd avx2|sse4.2`**: paint at that SIMD level, rather than the one the CPU has. The CPU must
  have it.
- **`--report`**: say on stdout where the page and the toolbar's buttons are on the screen, each
  page shown, once settled, with a hash of its pixels, and each error a page's script makes: for a
  gate to read.
- **`--no-scripts`**: open with the `JS` switch up, pages' scripts not run.

## Exit status

0 when the window was closed; 2 for a command line `nxweb` cannot read; 1 if it could not open its
window, or the compositor went away.

## See also

`fetch(1)`, `desktop(1)`
