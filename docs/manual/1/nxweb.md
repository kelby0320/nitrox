# nxweb — browse the web in a window

## Synopsis

```
nxweb [URL]
nxweb [--simd avx2|sse4.2] [--report] [URL]
```

## Description

`nxweb` opens a window showing a web page: its title bar, a toolbar of back, forward and reload,
the address field, and the page, with a scrollbar beside it. It draws pages with Blitz, an HTML and
CSS engine, on the CPU. With no URL it opens `about:blank`, the address field holding the keyboard.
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
again, and so does reloading it.

## Keys

- **Alt+Left**, **Alt+Right**: back, forward.
- **F5**, **Ctrl+R**: reload, fetching the page and what it names anew.
- **Escape**: stop a page loading, or put the address back while it is being edited.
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
- **keeps the pages and resources it fetched, 32 MiB at most**, for back, forward and the page's
  own; a reload takes nothing from them;
- **fetches six of a page's resources at once at most**, and a page beside them.

What a fetch refuses, a name with no address, a certificate refused, a timeout, is said on a page of
its own. A server's own page for a status of 400 or more is shown.

## Here, for now

- **No scripts**: a page is shown as its HTML and CSS make it.
- **Pages in UTF-8**: a page in another character set is read as UTF-8.
- **No downloads**: an answer that is not a page, text or an image is said so on a page.
- **A body larger than 16 MiB**, and an image of more than 16 million pixels, are refused.
- **Text typed is US ASCII**, as the keyboard map's is; **the cursor is always the arrow**; there is
  no zoom, no tabs and no bookmarks.
- **A form's file field** cannot be filled in.

## Options

- **`--simd avx2|sse4.2`**: paint at that SIMD level, rather than the one the CPU has. The CPU must
  have it.
- **`--report`**: say on stdout where the page and the toolbar's buttons are on the screen, and each
  page shown, once settled, with a hash of its pixels: for a gate to read.

## Exit status

0 when the window was closed; 2 for a command line `nxweb` cannot read; 1 if it could not open its
window, or the compositor went away.

## See also

`fetch(1)`, `desktop(1)`
