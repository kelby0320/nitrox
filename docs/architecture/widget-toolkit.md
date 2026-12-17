# Nitrox: The Widget Toolkit

**Status: built (2026-08-11, last checked 2026-09-22, when the desktop refresh's Part A added a real `Theme::dark()`, Part B rounded the frames — `Node::Outline` — and Part C gave menus owned labels, hints, swatches and a header, and shapes inside a surface `Node::RoundedFill`; Part G added a text scale and a bold weight, `scaled` and `bold`, Part D gave a field a rounded edge — the accent ring when focused, `border` at rest — and Part H restyled the tab strip, added `status_bar` and `pill`, put a dim subtitle beside a title and the accent on a focused window's edge, Part I gave a list columns, cells and row swatches, and Part J added `mono`; after Part K the current tab gained its outline and the title-bar buttons, a tab's `×` and the `+` a hover; checked again 2026-10-07, when Phase 6 Part F gave a list row a trailing `RowButton`, and 2026-11-16, when pre-Phase-7 Part F.1 made a click the left button's and gave a right press `on_context` and a middle click `on_middle`, and F.3 gave every application one menu window, `menu::Host`, and `MenuState` a context menu, F.4 a list its menus, `list_view_with_menus`, and F.5 the menu key, a context menu's rows from its bar, and a text area's point below a cell), and this document describes what exists.**
M15 added `center` / `center_v` to the layout vocabulary — the first wrapper that *moves* its
child — and gave `text_area` a scrollbar, a wheel and pointer events of its own, with both it and
`list_view` following their caret or selection once per change rather than every frame; §7 and the
catalogue below carry both. M14 Part D added `click.rs` — a pure run counter that answers "how many clicks is this", given a
position and a time, so a double click needs no clock inside a module that may not have one.
`window::Child` hosts **top-level** windows as of M14 Part B, which is what lets one process own
several — `nxterm`, `nxfiles` and `nxedit` do. M14 Part C added `chooser.rs` — a file chooser as a
widget over a
listing the application supplies, one tree for both Open and Save As; see §8.3.
`Router` captures the widget that *carries the handler* rather than the deepest one
under the cursor (2026-09-04) — see §8.2, which is the one place a reader will look after losing
a click. M14 Part A added `menu.rs` — the *whole* of a drop-down menu as a value: a table of
items with accelerators, separators and per-item availability, the open/anchor/cursor state, the
keyboard, and the two builders that turn them into a bar and a popup. `nxterm`, `nxfiles` and
`nxedit` had
been carrying their own copy of the second half. M12 Part A added `window::Child` — the toolkit's first module that is not a function of
values, and the one that closes §11's multi-window deferral for the windows an application opens
beside its main one. M7 Part A added `text_field` and `list_view` to the set — see §8, which records why
the *text area* arrived in M10 Part C, six milestones after this section reserved a space for
it — and a single line was never the same widget. M9 Part A added
`title_bar` and, with it, `on_press_down` — the first handler in this toolkit that fires on the
press rather than on the click. Milestone 4 built
all of it: the retained tree and the declarative `view` (`userspace/libui/src/element.rs`),
measure/arrange layout (`layout.rs`), the keyed diff that damage falls out of (`diff.rs`),
per-buffer damage accumulation (`damage.rs`), event routing with implicit capture
(`route.rs`), painting within a damage rectangle (`paint.rs`), and the widget set —
`button`, `scrollbar` and `menu_bar` (`widget.rs` and its modules), and the `custom` escape hatch
(`element.rs`) — to which `menu.rs` added the drop-down (§8.1). Text is real
TrueType through `libdraw::text`, rasterised from a font read off the root filesystem at
runtime — the proportional face the theme names (§11), since M11 Part D. `reference.rs` is
the fixed picture `cargo xtask check-display` renders on the host and compares against the
guest's screen pixel for pixel.

**What is specified here and not built**, each with its reason in place: the **application
runtime** (§2.2 — every piece of the loop exists and nothing owns the sequence; M5's terminal
assembles it by hand and is the first application to do so). **Theming** (§11) left this list in
M11 Part B, in the half that matters to this crate: there is one `Theme`, it is `libdraw`'s
because the compositor needs it too, and `Palette` folded into it. Where its values come from is
Part C's. The **text
area** left this list in **M10 Part C**: §8 said it would arrive when an application posed real
requirements rather than hypothetical ones, and M10's editor posed them. It gained **undo, redo
and find** in M12 Part C — where the decision was the *grouping*, not the stack: a word, a line, a
run of deletions, and any movement or save between them, and **paste** in **M12 Part E** — one
undo step, and returning the range it occupies so a kill-ring cycle can replace it. The **tab
strip** left the list in **M12 Part D**, wanted by two applications in the same part — and taken
by the third, `nxterm`, in M14 Part B. **Multi-window
applications** left it in **M12 Part A**, in the half a trigger asked for: an editor's
confirmation is a real `dialog` window, and what a window rather than an application holds is
`window::Child`. A *main* window is still each application's own loop. The menu's **popup half** left this list in M5 Part B and left the toolkit
entirely in M6 C3: a menu is a `popup` *window* now, parented to its application's window,
positioned by the client at the anchor `locate` gives and clipped by the **screen**. A layer can
only be clipped to its parent, which is not what a menu needs. **It came back in M14 Part A** —
not the window, which is still the application's, but everything the window *contains* and the
state that decides whether it exists at all. See §8.1.

Everything else below describes running code. Three sections carry a **banner** marking them as
the design argument for something now built, rather than a description of a gap — §9.1 the
focus record, §9.2 key repeat, §9.3 the cursor — and two bullets in §2.1 and §11 carry a
parenthetical striking a claim that was true when written and is not now.

**Graduated from `design/` 2026-08-12**, as Milestone 5's first prerequisite. It sat in
`design/` for a day after the code landed, which root `CLAUDE.md` tells every session to read
as "not current behaviour" — so a fresh session was told the toolkit was hypothetical.

**The body was audited against source line by line on 2026-08-12**, in the PR's review, after a
first pass rewrote only this Status line and left the four hundred lines it vouches for
unchecked. That pass shipped a document asserting that key repeat and the cursor did not exist,
that `libdraw`'s font was a bitmap, that userspace took no external dependencies, and that a
runtime existed which does not — while claiming to be verified. Design settled with the
maintainer 2026-08-10; the reasoning below is unchanged from that pass except where a banner or
a parenthetical says otherwise.

**Companion documents.** [`display-substrate.md`](display-substrate.md) states the
principles this rests on — client-side rendering, damage-rectangle commits, the compositor
owning window focus. [`ui-composition-model.md`](ui-composition-model.md) owns what a window
*is*; this document owns what is inside one.
[`input-subsystem.md`](input-subsystem.md) owns everything up to a `KeyEvent` arriving at a
window; routing it to a widget starts here.

---

## 1. What decides how big this is

The plan's rule is that **the terminal decides how much toolkit exists**, and that minimal
is a requirement rather than a compromise. That rule has to survive contact with a document
that could happily specify a hundred widgets, so it is worth stating what it actually
forbids: any widget, property, or layout feature that Milestone 5's terminal does not use is
not in Milestone 4. Not "deferred pending review" — absent, with a note here saying what
would bring it back.

This is not asceticism. A toolkit's API is the hardest thing in this tree to change later,
because every application encodes it. The way to keep that surface honest is to let a real
application pull each piece into existence.

**One consequence, found while writing this.** Plan Part C lists *a text area*. Milestone 5
Part B says the terminal's grid is **a custom-drawn widget of its own**, because "a
terminal's selection, wrapping and scrollback semantics are not a text editor's, and bending
a generic text area to serve both would distort the whole text stack". Both cannot be right:
if the grid is custom-drawn, nothing in Milestone 5 uses a text area, and by the rule above
it should not exist yet. §8 resolved it by waiting.

**And the wait vindicated the quoted sentence** (M10 Part C). The text area exists now, an
editor uses it, and it shares nothing with the grid — because the two are different problems,
exactly as M5 Part B said: a grid's line is as wide as the screen and rewraps on resize, a text
area's is as long as somebody typed and never wraps. Had it been built in M4 to satisfy a plan
item, it would have been built *for the terminal*, which is the distortion that sentence names.

---

## 2. The model: a retained tree with a declarative face

Two axes get conflated in toolkit discussions, and separating them is most of the decision.

**Does a widget object exist between frames?** *Immediate mode* says no — `ui.button("OK")`
is called inside a draw loop every frame and no Button is stored anywhere. *Retained* says
yes: a persistent tree of nodes. **Nitrox is retained.** Immediate mode redraws everything
every frame, which throws away the damage-rectangle model the whole display arm is built on,
and it needs a continuous loop where this system has no vsync to pace against.

**How does the application talk to that tree?** This is the axis that matters, and both
answers are retained:

- **Mutation** (Windows Forms, GTK, Qt). The application holds widget handles and changes
  them: `label.set_text("Cancel")`. Widgets call back into the application. State lives in
  two places — the model and the widgets — and keeping them agreeing is the application's
  job.
- **Declarative** (Elm, and Iced after it). The application holds *state*. It writes
  `view(&state) -> Element`, a description of what the UI should look like right now. The
  runtime diffs that description against the tree it already has and updates only what
  differs. Events come back as `Msg` values folded into state by `update`.

**Nitrox takes the declarative shape.** Two reasons, both specific to this project rather
than to fashion:

**`view` is a pure function, so it host-tests.** Every subsystem in this tree has a pure
library half tested on the host in milliseconds and a thin syscall shell around it —
`libinput`'s interpreter, the compositor's `WindowStack`, `InputRouter` and `Outbox`. A
mutation toolkit's correctness lives in *ordering*: did every path that changed the model
also update the widget, and in the right order. That is exactly what host tests reach badly.
`view(state) -> Element` is a value in, a value out.

**Damage becomes derived rather than remembered.** Under mutation, every widget must
remember to invalidate itself when it changes; miss one and a stale rectangle appears only
under load. Under a diff, the changed nodes' bounds *are* the damage. This project has spent
two milestones finding places where the code did not do what its comment claimed; an
invalidation discipline is that failure mode by construction, and a derived one is not.

### 2.1 What this costs, stated plainly

- **Allocation per update.** Building an `Element` tree allocates on a hand-rolled heap.
  Mitigated by rebuilding on *events* rather than at frame rate — there is no animation loop
  — and by trees that are small. It is still real, and §6.3 bounds it.
- **Identity is now a design problem.** A diff must decide whether the third child this time
  is the same widget as the third child last time. §4 settles it, and gets it wrong loudly
  rather than quietly.
- **More machinery than mutation**, for one application at first.
- **It is a shape, not a port.** No ecosystem crate is involved — the toolkit is written here,
  borrowing Elm's structure rather than any implementation of it.

  (This bullet also asserted that "the kernel and userspace take no external dependencies",
  which was true when it was written on 2026-08-10 and stopped being true the next day.
  Userspace takes crates and the kernel does not; `userspace/CLAUDE.md` states the bar each one
  clears, and `libdraw` takes `ab_glyph` and `libui` takes `libm` under it. The claim was never
  the point being made here, and is struck rather than repaired.)

### 2.2 The application's loop

```rust
fn update(state: &mut App, msg: Msg);
fn view(state: &App) -> Element<Msg>;
```

Everything else is: wait for events, translate them to `Msg`, call `update`, call `view`,
diff, paint the damage, commit. An application should never touch a buffer, a damage
rectangle, or the event queue.

**The pieces of that loop are built and the loop itself is not.** `libui` has `Element` and
`view`'s return type (§3), `Tree::update` for the diff (§4), `Router` for events (§7),
`BufferDamage` for accumulation (§6.2) and `paint` (§6) — and, one layer down since M9 Part D,
`libsurface::buffers::BufferPool` owns the *pixels*: allocating the shared memory, attaching it,
and replacing it at a new size when a window is resized, which is the piece with an ordering rule
in it and the one an application would get wrong quietly. But there is no `libui` module that
owns the sequence. An application wires them together, and so far exactly one does, for a
fixed picture with no `update` and no `Msg` dispatch (`libui::reference`, which the display
gate renders).

Whether the loop becomes a `libui` runtime or stays the application's is **an open question
this document should not pretend to have settled**, and Milestone 5's terminal is the first
thing that will answer it: it is the first application with state, messages and a reason to
re-`view`. The signatures above are the shape either answer takes.

---

## 3. `Element`, and what a widget is

`Element<Msg>` is a **description**, not a widget: a node kind, an optional key, layout
properties, and children. It is built fresh by `view` and dropped after the diff.

A **widget** is the retained counterpart: the node the runtime keeps between frames, holding
whatever state the description does not carry — a scrollbar's drag origin, a menu's open
item, a custom widget's opaque payload. The diff's job is to pair each `Element` with the
widget it corresponds to, update it, and paint what changed.

The split matters because it says where state may live. **Anything the application owns
belongs in `App` and arrives through `view`.** Widget-retained state is strictly
*interaction* state — mid-drag, mid-keypress, mid-animation — which the application has no
opinion about and would be tedious to thread through `Msg`.

---

## 4. Identity: how the diff knows which widget is which

The diff walks the old widget tree and the new `Element` tree together. Two nodes pair if
they are at the same position under the same parent **and have the same kind**. A kind
change destroys and rebuilds, which is correct: a button is not a scrollbar with different
properties.

Positional identity is wrong for one case, and it is a common one: a **list whose items are
reordered, inserted into, or removed from**. Positionally, deleting the first of five rows
makes every later row pair with its neighbour, so row 2's widget state — its scroll offset,
its half-finished drag — silently belongs to row 3.

So: `Element` carries an optional **key**. Within a parent, keyed children pair by key
rather than by position. Unkeyed children pair positionally, which is right for the fixed
structural nesting that makes up most of a UI.

**The failure is made loud rather than avoided**, and the rule has to be about *change over
time*, not only about one frame's internal consistency. Two things are errors the runtime
detects and reports:

- A parent whose children are keyed **inconsistently within a frame** — some keyed, some not.
- A parent whose **keyed-ness changes between frames** — keyed last time, unkeyed this time,
  or the reverse.

The second matters because each frame can be internally consistent while the pair is not, and
`view` being a pure function of state makes it easy to reach:
`if state.compact { column(rows) } else { column(keyed_rows) }`. Neither the mixed-keying
check nor a uniqueness assert fires, the diff silently falls back to positional pairing, and
the result is exactly the "wrong row remembered my selection" bug this section exists to
prevent. Debug builds additionally assert that keys within a parent are unique.

All of it is cheap, and the alternative is a class of bug nobody diagnoses from the symptom.

---

## 5. Layout

Two passes, the model Flutter uses and the one that survives contact with a scrollbar:

1. **Measure.** The parent passes *constraints* (a min/max width and height) down; each
   child returns the size it wants within them.
2. **Arrange.** The parent assigns each child a rectangle in its own coordinates.

Containers, and no more than these:

| Container | What it does | What in Milestone 5 needs it |
|---|---|---|
| `column` / `row` | Stack children on one axis; each child is fixed-size or takes a share of the remainder (`flex`) | The terminal's vertical split: menu bar, grid, status |
| `dock` | Pin children to an edge, the last child fills the rest | The scrollbar on the right of the grid |
| `stack` | Overlay children in paint order, positioned within the parent | Menu popups over the grid |

Plus `padding`, fixed `sized`, `center` / `center_v`, and `offset` wrappers. That is the whole
layout vocabulary.

**And `center`, which is the one wrapper that *moves* its child** (M15 Part C) rather than passing
its rectangle through: it measures as its child, and places that measured size in the middle of
whatever the parent hands it beyond. So a `center` given only what it asked for changes nothing —
centring happens in the slack. Rounding leaves the extra pixel on the right and the bottom.

It is the one thing `padding` cannot express. A label centred with padding is a label whose insets
have to be recomputed for every string and every window width, which is §5's layout engine written
in application code; before this every button's text sat against the top-left of a face usually
much wider than the word on it. **Down is always, across is a choice**: `center_v` centres
vertically and leaves the child at its rectangle's left edge, which is what a label *beside* a
control wants — the file chooser's path next to its up button. Centred across too, a short path
floats in the middle of the dialog and its left edge moves as the string grows.

**And `ink`, which is a wrapper that changes no geometry** (M14 Part G): it measures and arranges
exactly as its child and colours everything inside it that draws ink, text and icons alike, with
the innermost winning. Before it, every glyph in this toolkit was `theme.foreground`, because
`Node::Text` carried only a `String`. A wrapper rather than a colour on the text node because ink
is *inherited*: a coloured run is usually several nodes — a highlighted keyword under a selection
is a `stack` of a fill and a text — and the alternative is every leaf carrying a colour its parent
has to remember to set.

**A window says what it is showing beside what it is** (Part H). `title_bar` takes an optional
subtitle and sets it in `foreground_dim` at the body size, beside the bold title: the browser's
directory, the editor's kind. The terminal's would be its shell's working directory, which
nothing can tell it yet — that is Part K.

**A focused window is edged in the accent** (Part H), which is the design's own focus cue. The
client draws it, because a client knows its own focus and the compositor draws no chrome; we keep
the tinted title bar as well, which is the refresh's one deliberate divergence from the design.

**And `scaled`, `bold` and `mono`, which change the text's size, weight and face the same way**
(desktop refresh, Parts G and J). The theme carries one size, `font_px`, and text is set at one of three steps
derived from it: `TextSize::Body` is that size, `Small` is ⅞ of it and `Large` 13⁄12, and no step goes under `MIN_FONT_PX`. Those are
the design's proportions around its 11.5-pixel body: its status bar and secondary columns are
10 to 10.5 pixels, and its top bar 12.5. `bold` sets text in the
face's bold companion, `libdraw::text::Font::bold`, which `load_ui_font` attaches only to the built-in
face; a face with no companion draws "bold" at its regular weight. **`mono` is the same
arrangement for the fixed-advance face** (Part J): a window is painted with one face, so a
surface that wants a second — the editor's buffer — carries it as a companion rather than
changing every paint signature. The theme names that one (`font_mono`), so a client loads it and
attaches it; the face is chosen fixed-advance first and the weight within it.

**A caller that turns a pixel into a column must measure in the face the text is *drawn* in.**
The editor names the pair in one constant, `nxedit::BUFFER_STYLE`, because a caret measured in
the proportional face while the buffer is set in the fixed-advance one lands further from the
pointer the further into a line it goes — and nothing about the press looks wrong. Both are inherited like `ink`,
with the innermost winning. **Unlike `ink`, both change geometry**, because they change what the
text inside measures. So `measure` and `arrange` carry a `TextStyle` down the tree beside the
constraints, and `Metrics::text_size_as` answers in it. Each is a distinct `Fingerprint`, so
changing a step or a weight alone repaints even where every rectangle stays put. Three steps
rather than a free size, because a second number in the tree would be a second theme: the steps
move together when a person changes `font_px`, and a hard-coded 14 would not.

**Not a CSS box model.** Margins-collapsing, floats, and inline flow are an enormous surface
for a system whose first application is a rectangle with a bar on top.

**Absolute positioning exists for exactly one thing: overlays.** `offset(dx, dy, child)` shifts
a child within its parent at the child's own *measured* size. The general prohibition still
holds and the reason is unchanged — a terminal is resized constantly, so a layout built from
coordinates is a layout engine written in application code, recomputed by hand on every resize.
That argument does not reach a popup, whose entire definition is "here, under the item that
opened it": there is nothing to recompute, because the position is derived from another
element's laid-out rectangle (`locate`) rather than chosen. Added in M5 Part B, when the
terminal's menu became the first thing to need it.

Two properties keep it from becoming general-purpose positioning by the back door. It changes
its **own** rect, not merely its child's, so the containment invariant below holds. And that
rect is **clipped to its parent**, so an overlay bigger than its container is cut off rather
than escaping — which is the same rule as §5's "a menu clipped to its window is not a menu",
one level down. A menu that must escape its *window* is a `Role::Popup` window, not a node.

**Layout runs on the diff's result**, not on every event: a node is re-measured only when its
own properties changed, or an ancestor's constraints did. A pointer moving across a static
window costs no layout at all.

---

## 6. Painting, and how invalidation becomes a damage rectangle

### 6.1 The wire decides the shape

`Surface::Commit` carries **exactly one** damage rectangle
([`rsproto-surface-ops.md`](../spec/rsproto-surface-ops.md)). So the toolkit unions dirty
regions into one rectangle rather than tracking a list. That is a decision already made by
the protocol, and this document is recording it rather than re-opening it.

The union is coarse: two small changes at opposite corners damage the whole window. That is
acceptable while a window is one buffer being blitted; if it ever stops being acceptable,
the fix is a multi-rectangle `Commit`, which is a protocol change and belongs there rather
than here.

### 6.2 Damage is per buffer, not per frame

This is the subtlety that must be designed in rather than discovered, and the first thing to
say is that **"per buffer" and "per frame" are not alternatives** — they answer different
questions, and a first implementation typically notices only one of them:

| Question | Answer |
|---|---|
| What must the **client redraw** into the buffer it just acquired? | Damage since *that buffer* was last drawn — **per buffer** |
| What must the **compositor copy** to the screen? | Damage since the *last commit*, because the screen shows the last committed buffer — **per frame** |

A window has **two or more buffers**. The client draws into a free one while the compositor
reads another. Suppose damage in frame *n* is rectangle A and in frame *n+1* is rectangle B.
Buffer 0 is drawn in frame *n* and released during *n+2*; when it comes back it is missing
**both** A and B — its pixels are from frame *n−1*. Repainting only the current frame's delta
leaves the rest stale.

So each buffer carries **its own accumulated damage** since it was last drawn. Every commit
adds its damage rectangle to *every other* buffer's accumulation. On acquiring a buffer, the
region to repaint is that buffer's accumulation, and drawing it resets that accumulation to
empty.

**The `Commit` damage sent to the compositor is that same accumulation.** It is a *superset*
of what actually changed on screen, so the compositor copies slightly more than it must —
which is safe, where copying less is not. Splitting the two quantities to send a minimal
rectangle is a later optimisation and needs a reason; at one blit per frame there is none.

The bookkeeping is one rectangle per buffer: union on commit, reset on acquire. That is
small enough to be worth stating why the obvious cheaper design was not taken. **Redrawing
the whole buffer every time** removes per-buffer state entirely and is always correct — but
it permanently constrains every widget's paint to be cheap enough to run on every event, and
for the terminal that is re-rendering every glyph per keystroke. The constraint outlives the
ten lines it saves.

Getting this wrong produces stale rectangles that appear only when the compositor is slow
enough to hold a buffer for more than one frame — i.e. under load, and not in a test. It is
called out here because it is invisible in the simple case and the simple case is what a
first implementation exercises.

### 6.3 What triggers a repaint

Only three things:

- A `Msg` was folded into state, so `view` ran and the diff found differences.
- A widget's own interaction state changed (a button became pressed).
- The window was resized or first mapped — a full-window repaint.

There is no clock and no idle redraw. A window nobody is touching costs nothing, which is
also what makes the per-update allocation in §2.1 acceptable: it happens per *event*, not
sixty times a second.

---

## 7. Event routing

### 7.1 Pointer

Hit-test the arranged tree **topmost-first** — the reverse of paint order, so an overlay
menu takes the click that visually landed on it.

**The handler may be on an ancestor of what was hit, and dispatch walks up to find it.** A
composite widget is built from parts — `button` is a `Stack` carrying `on_press`, with a `fill`
and a `text` inside it — so the deepest widget under the cursor is one of the *parts*, which
handles nothing. `on_press` and `on_pointer` are therefore looked for on the hit node and then on
each ancestor in turn, and the first that has one receives the event **in that widget's
coordinates**. This is the same rule §7.2 states for keys, arriving late: until M6 C3 no button
in this toolkit was clickable, because every click landed on a label.

**Focus does not walk up.** It is a claim on the keyboard rather than a response to this event,
and an ancestor that is `focusable` without an `on_key` — which `button` is — would take the
keyboard from whatever had it and handle nothing. Clicking a menu bar killed typing until this
was made an exception.

**A press going down is a separate handler from a click, and a nearer click shadows it.**
`on_press` is a *click* — a release inside the widget that took the press — because pressing a
button and sliding off it is how a person cancels. That is the wrong moment for a gesture that
*begins* at the press: a window dragged by its title bar has to start following the pointer when
the button lands, not when it comes up, by which time the drag is over. `on_press_down` fires at
the press, and is suppressed when a nearer ancestor of the hit node has an `on_press` — so a title
bar can carry a drag and hold buttons, and pressing close does not also move the window. The
shadowing rule is the toolkit's, not the widget's: a widget that handles clicks handles the press
that begins them (M9 Part A).

**A click is the left button's** (pre-Phase-7 Part F.1). `on_press` and `on_press_down` answer the
left button only. Until then they answered whichever button took the capture, so a right click on a
close button closed the window, and one on a file in Files could open it.
- **A right press goes to `on_context`**, the nearest on the hit's path, at the press: a menu opens
  on the press.
- **A press opens a gesture only with no other button held**, by the event's own `buttons`. One that
  joins a held button belongs to that gesture, even where nothing captured the first, so it fires no
  `on_press_down`, no `on_context` and no click: a menu asked for mid-drag would be asked of what
  holds the capture, not of what is under the pointer. A press made alone ends any capture left
  over, as a grab the compositor loses with buttons down closes with a release that still reports
  them.
- **`on_context` carries no point**, like every press handler. A widget that needs where the press
  landed reads it through its own `on_pointer`, which still sees every button.
- **A middle click goes to `on_middle`**, pressed and released inside as a left click is. The shell's
  task buttons close their window on it.
- **The capture still opens on whichever button goes down first**, so a release outside or a drag
  still reaches the widget that took it. Click-to-focus still follows every button.
- **A scrollbar's `ScrollGrab` answers the left button alone**, so a right press on a list's
  scrollbar cannot both scroll it and open the list's menu.

**A press captures.** Every pointer event up to the release of the last button goes to the
widget the press landed on, even after the cursor leaves it. This is the same rule the
compositor applies between windows, one layer down, and it exists for the same reason: a
drag that ends outside a scrollbar must still deliver the release, or the scrollbar believes
it is still being dragged forever. Coordinates are widget-local and **signed**, because
mid-capture they are routinely negative.

Enter and leave are synthesised at widget boundaries the same way the compositor synthesises
them at window boundaries, and suppressed during a capture for the same reason — **and for a
wheel**, which moved no cursor and so crossed nothing.

**The wheel has a handler of its own** (`on_wheel`, M14 Part I), and never arrives at
`on_pointer`. It bubbles like everything else, and that is exactly why it cannot share: the
thing that scrolls is rarely the thing under the cursor — a row in a list, a cell in a grid —
so a wheel delivered to `on_pointer` would stop at the first widget tracking the cursor for
*any* reason, hover included, and be silently dropped there. Claiming it is a statement a widget
makes ("I scroll"), not one it is assumed into by having an opinion about the pointer.

A wheel opens no capture, fires no `on_press` and moves no focus. Nothing about it is a press,
and each of those is a separate branch that would otherwise fire on a record whose `flags` and
`buttons` happen to be zero.

### 7.2 Keyboard, and the second focus

**There are two focus concepts and they must never share a field.** The compositor decides
which *window* has focus. The toolkit decides which *widget* within a window has it.
Conflating them is the classic source of typing arriving in the wrong field, and it is why
this milestone needs the compositor to start telling clients about the first one (§9.1).

- ~~**Widget focus is a path** to a node in the tree~~ — **a widget id**, as built. A path
  breaks under exactly the reordering that keys exist to survive: delete a row above the
  focused one and the path now names its neighbour. The id was not in this document because
  it did not exist when this was written; it arrived in Part A, and focus is the second thing
  after the diff to need it. Paths are still how a *frame* reaches a widget — `path_to_id`
  resolves one each time — but nothing stores one across frames.
- **Tab traverses** it in tree order among widgets that accept focus.
- A key goes to the focused widget; if it has no handler **or its handler declines**, the
  event bubbles to ancestors. That is how a menu accelerator works without every widget
  knowing about menus — and declining is what makes it possible at all: with a handler that
  cannot decline, a focused text field swallows every accelerator, and this bullet describes
  something unreachable. `on_key` therefore returns `Option<Msg>`.
- A key nothing claims returns nothing. There is no separate "reaches the application" step:
  the caller *is* the application and still holds the event it passed in.
- A caret blinks, and a focus ring is drawn, only when the widget has focus **and** the
  window does. Two conditions, from two sources, which is exactly why they are two fields.

Losing window focus does **not** clear widget focus. Returning to a window must put the
caret back where it was; discarding it would make every window switch lose the user's place.

---

## 8. The widget set

Bounded by Milestone 5, as §1 requires:

| Widget | Why it exists |
|---|---|
| `text` | Labels in menus and the status line |
| `button` | Dialogs, and the menu bar's items |
| `menu` | The terminal's menu bar and its popups. **The popup half became `menu.rs` in M14 Part A** — see §8.1 |
| `scrollbar` | The terminal's scrollback |
| `custom` | The escape hatch: a node with an opaque payload, a paint callback, and raw event delivery |

**Two more arrived with Milestone 7 Part A**, by the same rule — an application needed them,
so they exist:

| Widget | Why it exists |
|---|---|
| `pill` | A window's one primary action — the editor's `Save`. The accent as a ground, with whichever of the surface's two inks stands further from it by weighted brightness: the paper in the light scheme, the text colour in the dark one. The inverse of every other control here, which is what makes it read as *the* action (desktop refresh, Part H) |
| `status_bar` | A window's foot: a ground, a rule on the edge that faces the content, and readings a step below the body in `foreground_dim`. A left slot and a right one (Part H) |
| `text_field` | The greeter's password box, the shell's Applications menu filter and its desktop-name prompt. Single-line, optionally masked. **Rounded, and edged at rest, since the desktop refresh's Part D** — it was a flat fill of `track`, which is the light scheme's own `--bg`, so a resting field on a window's ground was invisible; the greeter is where that showed, and today its field is the only one drawn at rest. Focused, the edge is the accent ring, rounded to the same curve |
| `list_header` | The header over a list's columns, built from the same spec the rows are, with the rows' own insets — so a heading cannot drift off the column under it (desktop refresh, Part I) |
| `list_view` | Files' places, the file chooser's rows (§8.3) and the reference picture's list; `list_view_with_menus` is the same list with a menu on the right button (§8.1), Files' listing and drives. Written for the window list and the launcher results, `desktop-shell.md` §5's "explicit toolkit *plus one model-backed list widget*", which the shell's panel menus replaced in the desktop refresh's C.2 |

**And the text area arrived in M10 Part C**, six milestones after this section first reserved a
space for it:

| Widget | Why it exists |
|---|---|
| `text_area` | The editor's buffer. Multi-line, with a cursor, a **selection**, a goal column for vertical movement, and a scrollbar and wheel of its own since M15 Part B. It **takes pointer events**: a press places the caret at the point (`TextAreaState::at_point`), a drag from there extends the selection, and a press on the bar scrolls or grabs the thumb. `TextAreaState` carries all of it; the widget draws the visible lines, the selection behind them and the caret. `point_below` is `at_point` turned back, a cell's bottom-left, where a menu asked for at the caret hangs, and `follow` has the next build follow the caret though nothing moved it (pre-Phase-7 Part F.5). `char_at` is the character a press is on, where `at_point` is the nearest boundary: a right press is inside a selection only on a selected character. `cut_selection` deletes the selection as one undo step of its own; the raw deletion every edit makes after opening its step is private |

**Its scrolling follows the caret's *line*, not its every move** (M15 Part D). Following on every
build is what a scrollbar cannot survive: `ensure_visible` runs each frame, so a view scrolled away
from the caret snapped back before the next paint and the thumb would not move. It re-follows when
the caret's line or column changes, when the text changes, or when the window's visible height
does — and stays where it was put otherwise. `ListState` follows its selection under the same rule.

**And M11 Part E added four more, from the same rule seen from the other side** — these came
from *driving* the desktop rather than from building an application, which is what a polish pass
is:

| Widget | Why it exists |
|---|---|
| `window_frame` | A window's own edge: a one-pixel border, rounded along the compositor's curve and drawn last as a `Node::Outline`, with the content flush against it (`WINDOW_FRAME` is 0 since the desktop refresh's Part B, which took away a three-pixel margin the design does not have) and the title bar at the top. **Publishes what it costs** — `WINDOW_FRAME_W`, `WINDOW_FRAME_H`, `WINDOW_CONTENT_X`, `WINDOW_CONTENT_Y` — because all four windowed applications (`nxterm`, `nxfiles`, `nxedit` and `nxweb`) subtract it from their own content size, and a widget built for one height and laid out at another is the bug `list_view` above already warns about |
| `window_frame_with_grip` | `window_frame` with a resize grip in its bottom-right corner, **inside the border and under it**: the grip is a layer before the border, so the border's curve is drawn over it. `nxterm`, `nxfiles` and `nxedit` used to stack the grip over the finished frame, which covered that corner's border |
| `popup_frame` | A menu or modal's edge, rounded like a window's. A popup is the one surface with nothing behind it to define one, and on a light theme its face and the window under it run together |
| `menu_item` | A dropdown row that highlights under the pointer, the way a selected list row does — they are the same thing seen twice |
| `ListState::drag_to` | Converts a pointer's y on a scrollbar into an offset. On the state rather than in each caller, so a list's thumb and `nxterm`'s grid answer the same question the same way |

### 8.1 The drop-down menu (M14 Part A)

`userspace/libui/src/menu.rs` is the whole of a menu **as a value**, and it is the only module in
the widget set that is a small type system rather than a function:

| Piece | What it is |
|---|---|
| `Accel` | A chord and how it reads — `Ctrl+Shift+T`. **Exact on modifiers**, not a subset test, so `Ctrl+V` and `Ctrl+Shift+V` are different chords |
| `Item` | An action — label, optional `Accel`, message, `enabled`, and `marked` — or a `Separator`. `marked` draws a bullet in a fixed-width column, so a menu that *sets* something says what it is set to (M14 Part D). Since the desktop refresh's Part C a label may be owned as well as `'static` (a `Cow`), a row may carry a `hint` — dim text in the chord's column that is only read, never matched — and a `swatch`, a small rounded square of colour in the leading column, which widens for the whole menu when any row has one so labels stay in one line. All three are the shell's Places and Applications menus: names from desktop entries, paths beside places |
| `Menu` | A title and its items |
| `MenuState` | Which menu is open, where each bar word sits, and where the keyboard is inside the open one. `toggle`, `close`, `set_anchors`, `anchor`, `key`, and `select_first` — the cursor on the first row Enter can choose, for a menu whose rows change under the keyboard (the Applications menu, narrowing as you type). **A context menu too** (pre-Phase-7 Part F.3): `open_context` at a window-local point, `context`, and `shown`/`shown_at` naming what is shown as a `Shown`. One state, so a window shows one menu at a time: opening either closes the other. `choose` drives whichever is shown from the keyboard and returns the chosen row's message |
| `Shown` | `Bar(index)` or `Context(serial)`: each context menu's opening bumps the serial, so `dismissed(shown)` closes only the menu that window was showing |
| `Host` | **The popup window a menu is shown in**, the one copy every application uses. `sync` opens, switches, redraws or closes it to match `shown_at`, asking the compositor to place a drop-down inside the work area and a context menu at its point (`Child::open_placed`), and reports what it did for the owner's log lines: `Synced`. `event` routes the popup's events: a `Dismissed`, a key, or the messages a pointer chose (`Routed`) |
| `KeyOutcome::Chose` | **Names the menu as well as the row.** Choosing closes, so a caller that asked `open()` afterwards would get `None` and lose the message |
| `bar` / `popup` | The two trees: one word per menu, and the open menu's rows. `popup_headed` puts a caller's element above the rows — the Applications menu's filter field — and the caller keys it, since it shares a column with rows that are all keyed |
| `accel_match` | The message whose item claims a key, from the same table the popup draws |
| `is_menu_key` | The keyboard's way to a context menu: the Menu key, or `Shift+F10` with no other modifier (F.5) |
| `bar_rows` / `sends` | A context menu's rows, taken from its window's bar by their messages, a `None` a separator; and whether a row of some menus sends a message, which choosing it closes (F.5) |

**A click on an open menu's own word closes it** (pre-Phase-7 Part F.3). The press dismisses the
menu at the compositor, and the same click's release then reached the word's `on_press`, which
toggled it open again: a boot showed it every time, the release 20 or 100 ms after the press.
- **The compositor sends a `Dismissed` after the press that caused it**, so a window's owner reads
  the press first.
- **Each owner tells the state what its window's latest pointer event held**, `buttons`, after
  routing it.
- **`dismissed` remembers the bar menu it closed only while a button is down**, until none is. A
  `toggle` of that menu in the meantime is the dismissing click's own release. A dismissal read
  after its release, from a right press or one released off a widget, holds back no later click.
- **An owner that forgot `buttons` loses only this**: a missing call leaves nothing held, so the
  menu reopens as before rather than eating a click.
- **A bar menu reached by Left or Right gives way to a press outside**, as one shown by a click
  does. A dismissal naming the menu it switched from, read after the switch, closes it too.

**The menu windows of `nxterm`, `nxfiles` and `nxedit` are one `Host`** (F.3). Each carried 80 to
125 lines that
opened, switched, closed and routed its drop-down's popup in its main loop. The shell's
`BarMenus` keeps its own: it keys a filter field, resizes as you type, makes its windows sticky
and logs as the manager.

**A list's menus are `list_view_with_menus`'s** (F.4): `list_view` with a `ListMenus`, the message a
right press on a row or on its button sends, and that of the space the rows leave below them, if the
list has one.
- **That space's menu hangs on the rows' column**, which a row's own shadows as the nearer, and
  **not on the element `list_view` returns**, which holds the scrollbar too: a right press on the
  bar asks for nothing.
- **`list_view` keeps its signature** for the lists with no menus: the chooser's, the reference
  picture's and Files' places.
- **`ListState::follow`** has the next build follow the selection though it has not changed, for a
  caller about to hang a menu from the selected row. Only the rows that fit are built, so a row
  scrolled away has nothing to hang from until the list follows it back.

**A context menu's rows that its window's bar also has are the bar's rows** (`bar_rows`), so a
label, a chord or whether a row is enabled cannot differ between the two: Files' Cut to
Properties, the editor's Undo to Select All, greyed while a field is open as the bar's are, and
the terminal's Copy to Clear Scrollback.

**Where a right press asks for a menu depends on who can measure it** (F.5). Files' rows carry
`on_context`. The editor's document and the terminal's grid read the press through their own
`on_pointer`, which sees every button: the editor needs the font to turn the point into a line and
a column, and keeps a selection the press lands in or places the caret first, so the menu's rows
act on what it shows. The Menu key opens the editor's menu at the next frame, the only place that
can measure the caret, and the terminal's at once, its cells being fixed.

**What it replaced.** `menu_bar` and `menu_item` already existed and every application used them;
what each one had written for itself was the *other* half — open/close state, the anchor capture
(a `Rect` in `nxterm`, a two-element array in `nxfiles`), the row keying, and the dismissal. The
editor had none of it and therefore no menus at all. What none of them had was the part a menu is
supposed to have: separators, unavailable rows, and arrow keys.

**One statement of a chord.** A menu that *says* `Ctrl+C` and a key handler that separately
*implements* it are two statements of one fact, and the pair drifts silently — the menu keeps
advertising a chord the handler stopped honouring, and nothing fails. `nxterm`, `nxfiles` and
`nxedit` now
route `Ctrl`-chords through `accel_match` against the table the popup draws, so there is one.
Disabled items do not match, for the reason arrowing skips them: an item that would do nothing
if clicked should do nothing if typed.

**An open menu is a keyboard mode, and an application says so through `enabled`.** `nxedit`
greys its whole bar while a text field is open, because `key` has always given every keystroke to
an open field — chords included — and a menu row that acted anyway was a way *around* that rule
rather than a second statement of it. This is the general shape: availability is the vocabulary
an application uses to say what it will refuse, and the refusal stays in place underneath.

**Every row is keyed, separators included.** `diff` rejects a parent whose children are only
partly keyed, so an unkeyed rule makes the whole popup undiffable — which shows up not as a
wrong picture but as a menu that opens, reports its size, and never draws a frame.
`the_popup_diffs_from_one_highlight_to_the_next` is the host test that pins it, and each
application has the same test for its own window.

**A disabled row is dimmed since the desktop refresh's Part B**, and this paragraph used to
record that it was not: "unavailable" showed only as a row that did not light under the pointer
and that arrowing skipped, waiting for the ink wrapper M14 Part G added. A popup now wraps a
disabled row in `theme.foreground_dim`, its chord column in the same, and a row marked
`Item::destructive` — the file browser's `Delete` — in `theme.deny`; disabled wins, so a greyed
row never shouts.

**Selection and hover are washes since the same part.** `Node::Wash` blends a colour at a
coverage over whatever is painted beneath it, and a selected row is the accent at 20%
(`SELECTION_COVERAGE`), a hovered row or menu item the accent at the scheme's hover coverage (10%,
18% dark) — the design's `--sel` and `--soft`. It replaced a one-pixel accent border around a
bevelled fill. A wash is half the colour under it, so every caller puts it in a `Stack` after the
ground it sits on, and `paint` clears a damaged area and draws the tree in order, which keeps a
repaint from washing over its own wash.

Two painting primitives arrived with them: `Node::Bevel`, a fill with the theme's gradient — a
*second* fill rather than a flag on the first, because a flat fill is correct from the clip alone
and a gradient is only correct from the node's own rect — and `Node::Icon`, the three window
controls drawn as shapes rather than typed as `_`, `[]` and `X`.

**A third, `Node::Outline`, arrived with the desktop refresh's Part B**: the one-pixel border of
a window or a popup, with rounded corners. It is painted *last*, over the content its corners
curve into, because the compositor now cuts a floating window's corners to
`libdraw::corner::WINDOW_RADIUS` and a square border painted first would lose its corners to the
cut. It blends at `libdraw::corner::border_share` — the share of the covered part of a pixel that
is border — because the compositor supplies the curve's own fade, so it is only for a surface the
compositor cuts to the same curve. **It is never a hit-test target**: painted last and spanning the
whole window, it would otherwise take every press in it and answer none of them, which is what the
first version did until `dialog_buttons_land_where_the_constants_say` failed.

**A fourth, `Node::RoundedFill`, arrived with Part C**: a flat colour with rounded corners,
antialiased against what is beneath it — `Framebuffer::fill_rounded_rect`. It is `Outline`'s
opposite case: a shape *inside* a surface, which nothing cuts afterwards, so it fades its own
curve. A task button or a desktop cell on the shell's bottom bar is two of them, the border colour
and then the ground a pixel in. Its shape comes from the node's rect and only the extent of the
repaint from the clip, for `Bevel`'s reason: a partial repaint through the middle of a rounded
button must leave that band's ends square.

**The waiting was the point, and it is worth saying what it bought.** This section's standing
reason was that "building an editor's widget remains a guess at requirements no editor has yet
posed" — and the requirements an editor actually posed were not the ones a guess would have
produced. Selection is the obvious one and would have been guessed; the **goal column** would
not have been. Without it, moving down through a short line and back up leaves the cursor at
the short line's end, and a person who pressed only vertical keys has had their column moved for
them. That is a rule you learn from using an editor, not from designing one.

**It shares no code with `libterm`'s grid, deliberately** (M10's plan states it as a non-goal).
The two look similar and are different problems: a grid's line is as wide as the screen by
construction and *rewraps* on resize, and a text area's line is as long as somebody typed and
never wraps. A later "these could be merged" now has something to argue against.

M7's `text_field` was and remains the narrow thing: a password box and a search box, with no
wrapping, no selection and no multi-line cursor. A single-line field is not a text area, which
is what §1's contradiction turned on.

**Interaction state that outlives one event lives in a value the application holds.** There are
two, both small and both pure: `click::Clicks`, which counts a run of presses so a second click
can mean a word (M14 Part D), and `widget::ScrollGrab`, which remembers where within a scrollbar
thumb a press landed so that taking hold of one does not move it (M14 Part I). Neither can live
in a widget — the tree is rebuilt every frame — and neither belongs in each application, which
is how two implementations of "is this a double click" come to disagree. §3 reserves retained
widget state for things the application has no opinion about, and nobody has an opinion about
where inside a thumb a button landed.

**What these widgets are, at the toolkit's seam.** Each ships a *state* type
(`TextFieldState`, `ListState`, `TextAreaState`) carrying the logic their callers would
otherwise each reimplement: key dispatch for the field, selection-follows-scroll for the list,
and the whole editing model for the text area. That is not a retreat from §3's "a widget is a
function": `Element::on_key` is a **function pointer**, so a widget cannot close over anything
to mutate, and the editing rules have to live somewhere the application can call. Putting them
next to the widget rather than in each caller is what stops two implementations of Home and End
existing.

**`text_area` also takes a list of coloured runs** — a line, a byte range and a colour (M14
Part G). Colours rather than token kinds, which is what keeps this toolkit out of the business of
knowing what a language is: the application scans its own text and looks the colour up in the
theme. The widget merges those split points into the ones the selection and the caret already
make, and **takes a run's bounds only where they are character boundaries of the line as it is
now** — because they are computed from the buffer as it was a moment ago, so an edit can leave
one naming bytes that are gone or landing inside a character.

**Two of the three are no longer pure functions of that state, as of M10 Part C.** `text_area`
and `list_view` take it by `&mut` and scroll it themselves, because a caller cannot be *required*
to keep part of a return value — `nxfiles` dropped `list_view`'s and shipped a selection that
never left the last visible row. `text_field` still takes its state by shared reference; it has
no scroll offset to maintain, so there is nothing for a caller to drop. The decision log's
2026-09-01 Part C entry carries the argument and the rework this leaves open.

`list_view` builds **only the rows that fit**, which is the point of it rather than an
optimisation: a hundred windows cost as many elements as fit on screen, and the diff walks
that many. It was designed against two callers deliberately — a window list is reordered in
place, a launcher's results are replaced wholesale — because a model API drawn for one
consumer is the failure §5 was avoiding. Neither calls it since the desktop refresh's C.2, whose
panel menus replaced both; Files and the file chooser do.

**A row can carry a button at its trailing end** (`ListRow::button`, a `RowButton`; Phase 6 Part F):
one glyph, dim and in full ink under the pointer with the tab close box's face behind it, as a tab
carries its `×`. Files' drives use it for eject. **It is pressed through the list's own
`activate`, with a key of its own**, so a list with buttons takes no more parameters than one
without and the caller tells the button from the row by the key. Over the button is still over the
row, which stays lit; a press on it is not a grab of the row, by the router's rule that a nearer
`on_press` shadows an `on_press_down`. The row's body and its button are both keyed — the body with
the row's own key, as a tab's label takes its tab's — since the diff wants a container's children
all keyed or none.

**A row with a button keeps its layers in place whether it is lit or not**, and so, since the same
day, does an inactive tab (`check-media` found it). The router finds the widget a press captured
by its id, and an id survives a repaint only while its siblings keep their positions. A lit row's
wash, and a hovered tab's face, used to be *inserted* before the content holding the button, so
when the press lit the row and the release arrived after that repaint — always, on an unfocused
window, since the raise is a repaint between them — the captured button was gone: the click was
lost, or landed on the row and opened the drive it meant to eject. An empty `text("")` holds the
slot now. **A layer that comes and goes goes after the targets, or holds its slot**; inside the
captured widget itself, its own children may move freely. Pinned by
`a_rows_button_keeps_its_click_across_a_repaint_that_lights_it` and its tab and title-bar siblings.

**A knock-on worth recording**: `deferred-decisions.md` gives key repeat the trigger "the
first text field — M4's toolkit". With no text field in M4, that wording would say the
trigger has not fired. It has, for a different reason: **holding a key in the terminal**
must repeat, and the grid is a `custom` widget receiving raw keys. The trigger was right
about the milestone and wrong about the widget.

**What the terminal added, which is §1's rule leaving a trace.** M4 shipped the widgets above
and stopped; M5's terminal then needed three things that were missing, and each is a small
public addition rather than a redesign:

| Added | Why the terminal needed it |
|---|---|
| `layout::locate` | Finding where the menu item was laid out, which is the anchor the popup *window* is created at (§5). `offset` was added here for the same job and is no longer used for it — a menu is a window as of M6 C3, and a `stack` layer cannot leave its parent |
| `ScrollState::offset_at` | `thumb()`'s inverse. M4 could say where a thumb goes for an offset but not what *grabbing* it means, so a scrollbar was a picture of a scrollbar |
| `diff::Tree::find_by_key` | `locate`'s companion — "which widget is it", where `locate` answers "where was it laid out". A window has to name the widget that starts with the keyboard, and tree order would give it to the menu button |

None of the three is speculative and none would have been designed right in the abstract:
`offset_at`'s centring rule, in particular, is a decision about how a drag feels that only a
real drag poses.

**Two more arrived with Milestone 9**, by the same rule and with the same shape — the terminal
needed them, so they exist:

| Widget | Why it exists |
|---|---|
| `title_bar` | Client-side decorations. A `Stack` carrying the window's title, an `on_press_down` for the drag, and a `TitleButtons` set at its right end — minimise, maximise, close, each `TITLE_BUTTON_W` wide, in that order from the left. Every button is an `Option<Msg>`: an absent one draws nothing rather than a disabled square, so an application that cannot be maximised has a bar with two buttons and no gap. **Each lights on hover** (after Part K), keyed `TITLE_MINIMISE_KEY`, `TITLE_MAXIMISE_KEY` and `TITLE_CLOSE_KEY` from the top of the key space, so a caller passes its `hovered` in: minimise and maximise on `face_pressed` with the glyph in full ink, close on `deny` with the further of the scheme's two inks — red for the one button that ends something |
| `resize_grip` | The other end of the same idea (Part E): a `GRIP_W` square of nested corner bands with an `on_press_down`, which an application stacks over its own bottom-right. Positioned by its caller, because where a window's corner is is the one thing this widget cannot work out for itself — and stacked rather than docked, so it costs no row of the content under it |

**Both ask and neither acts**, which is not the toolkit's rule but the protocol's:
minimising and maximising are the manager's operations, so the messages a client emits from
this bar become `Surface::RequestState`, and the shell decides
([`desktop-shell.md`](desktop-shell.md)) and says what it decided with `Surface::WindowState`,
which is what an application's maximise button follows. Close is the exception in both directions — a
client's own close button ends the client, and it is the *manager* that has to ask a client to
close, because only the compositor can reach a client's session. The grip's message becomes
`Surface::StartResize`, after which nothing reaches this client until a `Configure` arrives at the
end of the gesture: the compositor moves an outline of its own, and the shell sends the size.

The `custom` widget deserves emphasis rather than apology. A toolkit whose escape hatch is
an afterthought forces its flagship application to fight it; here the flagship *is* an
escape-hatch client, and that is the design working as intended — the toolkit supplies
chrome, layout, focus and input plumbing, and gets out of the way where an application
knows better.

---

### 8.2 What a capture is, and why it is not the deepest widget (2026-09-04)

`Router::capture` is the widget a gesture belongs to from its press to its release — it is what
makes a drag that leaves a button still that button's drag. It stores a **widget id**, and ids
come from the diff: `reconcile` keeps one when the node's kind matches and mints a fresh one
otherwise.

**It captures the node carrying a pointer handler** (`on_press`, `on_press_down`, `on_pointer`,
`on_context` or `on_middle`), searched from the hit outwards, so a widget that handles its own
events (`nxterm`'s grid is a `custom` node with `on_pointer`) captures exactly itself. That node
keeps its id across a hover change because `reconcile` keeps an id whenever the *kind* matches, and
a `menu_item` is a `Stack` lit or resting — **not** because applications key it, which they do and
which the regression test passes without.

**It used to capture whatever `hit_test` returned, which is the deepest node** — a button's
label, not the button — and that lost clicks. A press is also what establishes hover, so the next
frame draws that control lit; a lit `menu_item` or `button` is a three-layer stack where a resting
one is a single layer, unkeyed children are matched positionally, and every node inside is
re-identified. The captured label then names a widget the tree no longer has, `path_to_id`
returns `None`, and the release dispatches **nothing** — not misrouted, silently gone.

It was intermittent because it needs the press and the release in *different frames*, which is
exactly what a click on an **unfocused** window guarantees: the raise costs a recompose in
between. So "the first click on a window you have not touched yet does nothing" — random-looking,
and much commoner under KVM than TCG. It cost PR #280 a red CI run and two gate workarounds,
both since removed.

**Click-to-focus does not use the capture**, and that is load-bearing rather than incidental:
focus is a claim on the keyboard, and walking it up to a composite widget's outer `Stack` moves it
to something that claims keys and handles none (PR #223). It reads the hit node directly.

**Stale ids are the router's own problem.** `Router` forgets focus, capture and hover naming
widgets the tree no longer has, from inside `pointer`. That was a `pub fn prune` documented
"called after every diff" which three applications and a test client never called — a contract
with no honourers reads like a handled hazard and is worse than none. It is not what keeps a click
alive: a *re-identified* widget is still on screen, and forgetting the gesture drops the click as
surely as a stale id does.

### 8.3 The file chooser (M14 Part C)

`userspace/libui/src/chooser.rs` is a dialog for picking a file to open or naming one to save, and
it is the toolkit's answer to a question every application eventually asks. **It is a widget over
a listing, not a browser** (M14 decision 3): `libui` may not make a syscall, and that rule is not
bent for this one. The module renders and routes over entries it is *given*; the application lists
the directory with `libfs::list_directory` and orders it with `libfs::sort`.

| Piece | What it is |
|---|---|
| `Mode` | `Open` or `Save`. The two jobs differ in exactly two things — whether there is a name field, and what the accepting button says (`verb`) |
| `ChooserState` | Selection, scroll, and the name being typed. **The listing is deliberately not in here**: it belongs to whoever read it, and a copy would be a second answer to "what is in this directory" that could go stale unnoticed |
| `view` | The tree: a title, the path strip with an **up** button on its left, the rows, a name field when saving, and Cancel beside the verb |

**One widget for both jobs**, because a second would be this layout maintained twice and the first
divergence would be a chooser that looks different depending on why it opened.

**The path strip is not decoration.** A chooser that listed only names leaves a person guessing
which directory they are about to write into, which is the one thing a Save dialog must not be
vague about — and it is what makes the receipt an application prints about a chooser checkable.

**What the application still owns** is where it is, what is in it, and what a choice *means*: only
it knows which rows are directories, so `on_row` is sent for any row and descending versus
choosing is decided above. The keyboard is the application's too, for §7.2's reason — `route`
sends a key to a focused widget's handler, and whether a keystroke is an answer, a move or a
character is not something the toolkit can decide.

**It carries its own size, and `dialog_frame_sized` is why that is possible.** `dialog_frame`
hard-sizes to 340x132 — a two-line question and two buttons — and the sizing itself cannot be
dropped, because a `Dock` measures as everything it is offered and `Child::open` refuses a tree
with no natural size. So the size became a parameter. Built inside the fixed frame, the chooser's
list was drawn 29px tall against the 220 it was built for and its name field got no pixels at all;
worse than cramped, because `list_view` computes `visible` from the height it is *told*, so the
rows past the first two were unreachable and no scrollbar appeared to say so. **`list_view` does
not size itself** — every caller wraps it in a `sized` of the same height, and this one is no
exception.

**Every child of a keyed parent must be keyed, and this is where that bit.** `diff` refuses a
parent whose children are only partly keyed, so an unkeyed path strip beside keyed rows — or a
keyed button wrapped in an unkeyed `padding` — makes the whole dialog undiffable. That does not
present as a layout problem: `Child::present` returns false every frame and the window opens,
reports its size, and never draws. Three parents in this one tree had it.

## 9. Three things below the toolkit that Milestone 4 forces

They are described here because the toolkit cannot be designed without knowing their shape.

**All three are built** — the focus record in M4 Part B, key repeat and the cursor in Part C —
and each section below carries a banner saying so before its design argument. Where each was
*recorded* while it was still owed differed, and is worth keeping straight: key repeat was a
filed deferral in [`deferred-decisions.md`](../rationale/deferred-decisions.md); the focus
record and the cursor were gaps named in `rsproto-surface-ops.md`, which is now where the
contract for all three lives.

### 9.1 The compositor must tell a client about focus

**Built in M4 Part B; `rsproto-surface-ops.md` now specifies it (`FocusEvent`, op `0x0907`),
and that spec is the current contract.** The rest of this section is the design as it was
argued, kept because §7.2 reads against it — not as a description of what is missing.

A toolkit needs it: §7.2's caret and focus ring depend on it, and a window that keeps blinking
a caret while another window has the keyboard is straightforwardly wrong.

A new Surface record — one op, a boolean and padding — sent to a window when it gains or
loses focus. The compositor already knows: `focus_candidate` changes, and it can compare
against what it last announced. Delivery goes through the outbox like everything else, so
it cannot be displaced by input.

The record is small; the care needed is in **when** it is sent. Focus changes on window
creation, destruction, and raise, and each of those already has a path in the compositor.
**Creation is the one that bit** — it is the only op that replies with a window id, so a
compositor that announced from the "applied with no reply" path skipped it silently (PR #184
review). The implementation announces after every request instead, and compares.

### 9.2 Key repeat

**Built in M4 Part C.** The compositor generates repeats: `Repeat::after_key` decides when one
arms, `Repeat::due` advances it, and `KEY_REPEAT` (`value == 2`) reaches a widget through
`libui::route`. `rsproto-surface-ops.md` is the current contract. The rest of this section is
the design as it was argued, kept because it records *why* the compositor generates them — not
as a description of what is missing.

The record format already reserved `value == 2`
([`input-subsystem.md`](input-subsystem.md) §3), so no wire change was needed.

**The compositor generates repeats**, not each client, because it knows which window has
focus and so can stop a repeat when focus moves with no client involvement. The alternative
is Wayland's: send clients a repeat *rate* and let each implement its own timer. That is
better when clients differ in what they want repeated, which is a distinction nothing here
makes yet, and it costs every client a timer and a state machine.

**What it cost, stated accurately — and this was the estimate, which held.** The outbox retry
gave the serve loop a bounded wait, but it is armed *only while something is parked*, and a
held key with an empty outbox is precisely the not-parked case. So this was never "the timer is
already there": it took a second deadline source `min`-ed with the retry one, held-key state,
and re-deriving the deadline when focus moves. That is what was built. Two things the estimate
did not foresee: focus validation is **self-enforcing** — `fire_repeat` checks the repeat's
window is still the focus candidate, rather than clearing at every focus-moving site — and
**modifiers must not arm a repeat**, which cost a bug found in review (holding Ctrl repeated it,
and pressing Shift mid-run displaced the key that was actually held).

Delay and rate are policy with no configuration surface yet: `REPEAT_DELAY_NS` and
`REPEAT_INTERVAL_NS` in the compositor, named rather than spelled inline so that a settings
service owning them later is a change of provenance.

### 9.3 A cursor on screen

**Built in M4 Part C.** `WindowStack::present_into` composites the stack and then draws the
pointer over every damage rectangle; `check-display` asserts it is on screen. The rest of this
section is the design as it was argued — not as a description of what is missing.

Before it, nothing drew the pointer: the compositor knew where it was and the screen did not
show it. Tolerable for a gate that injects clicks at known coordinates, not for a person
opening a menu.

The compositor draws a fixed arrow after the window stack, and repaints both the old and the
new cursor rectangles on every move — both, because the cursor is *drawn over* the composed
stack rather than composited into it, so the pixels it covered are still on screen after it
moves. That is also why `compose_into` is `pub(crate)` and `present_into` is the only way the
server updates a region: three code paths recomposed without redrawing the pointer, and a click
erased it until the mouse moved next. **M13 Part A applied the same guard one layer out**
(2026-09-03): `present_into` is itself `pub(crate)` now, and the binary reaches the display only
through `compositor::Screen`, which composes into a shadow buffer and copies the finished damage
rectangles to the aperture. The reasoning is identical — the shadow mirrors the screen only while
every write goes through it — and so is the enforcement. Per-client cursor shapes — a text I-beam over
the grid, a resize arrow on an edge — are a protocol addition and are **not** in this
milestone; a single arrow is what the terminal needs to be usable.

Worth noting: this makes pointer motion damage the screen on every move, where before it
damaged nothing. The compositor's existing damage path absorbed it, but it is the first thing
in the system that repaints because a person moved a mouse, and it is where the compositing
loop's cost becomes visible.

---

## 10. Crate boundary, and a rename

`libui` *was* window lifecycle, buffers, commit/release, and the input queue: a **client of
the Surface protocol**, not a UI toolkit. The name was aspirational and the code went
elsewhere. Renamed in M4 Part A.

So:

```
libui        ← the toolkit: widgets, layout, focus, the diff
  ↓
libsurface   ← window, buffers, events                (what `libui` used to be, renamed)
  ↓
libdraw      ← pixels
```

The toolkit re-exports what an application needs, so an application links and imports one
crate.

**Why rename rather than invent a second name.** `libui` is what an application wants to
write `use libui::` for, and leaving it on the transport layer means every application
imports the aspirational name to get the thing it does not want. The rename is mechanical,
touches roughly a dozen imports, and is cheapest now — before a second client exists. It is
the same argument this project applies to filenames carrying version numbers: the cost of a
name that lies grows with every reference to it.

**Why not one crate.** The toolkit will be several times the size of the transport, and a
single crate has no enforced direction — a widget could reach into the channel. Two crates
make the dependency explicit and checked by cargo. It is the same separation the maintainer
chose between `libinput` and `libui` in Milestone 3, for the same reason: input is not UI,
and transport is not toolkit.

---

## 11. Deliberately not here

Each of these would be reasonable in a mature toolkit and none is needed by the terminal.

- **Animation and a frame clock.** §6.3 has no timer. Anything that moves on its own needs
  one, and a compositor-side vsync signal to pace it. Trigger: the desktop shell's window
  transitions.
- **Theming and styling** — *partly here since M11 Part B*. Colours and text size are one
  `Theme`, and it lives in [`libdraw`](../../userspace/libdraw) rather than in this crate: the
  compositor paints chrome too — a cursor, a drag outline, the ground between windows — and it
  does not link a widget toolkit, deliberately. `libui`'s `Palette` folded into it; the two were
  split by which *function* needed which, which is not a distinction between kinds of value.

  **Metrics are still constants**, and that is a decision rather than a leftover: padding,
  title-bar height and the resize grip stay compiled in because the gates click title bars at
  `+16` and close buttons at `-18` (the `chrome` table in `xtask`), and a gate that had to read a
  theme to know where to click could disagree with the thing it is checking (M11 decision 2).

  **Where the values come from is a file**, since M11 Part C: `/home/theme.toml`, read once by
  the shell and handed to every application on the setup record
  ([`theme-toml-schema.md`](../spec/theme-toml-schema.md)). A missing or broken file is the
  built-in theme, which is `Theme::light()`, and so is a file that names no `scheme`.
  **`Theme::dark()` exists since the desktop refresh's Part A** (2026-09-18), and a file reaches it
  only by saying `scheme = "dark"`: it is the palette a file starts from, never a fallback. (This
  sentence named `Theme::dark()` as the fallback until 2026-09-17, when that function had not
  existed since M11 Part E — and was flagged then because the refresh was about to make the name
  real while leaving the claim wrong.) A change takes effect when an application starts; pushing
  one to running windows is protocol work whose trigger is a control panel.

  **And the theme names the font**, since M11 Part D — two of them. `font_ui` is what this
  toolkit draws with and is *proportional*; `font_mono` is the fixed-advance face
  [`libterm`](../../userspace/libterm) measures a cell from. Until that part there was one
  `SYSTEM_FONT_PATH` and every client loaded it, so every label in every window was monospaced.
  `nxterm` was the one program that loads both until the desktop refresh's Part J, when the
  editor became the second: `mono` draws through the same face, so `nxedit` loads it and attaches
  it to the proportional one as a companion.

  **And widgets react to the pointer**, since M11 Part E batch 3 — which is later than it
  sounds: `Router::inside` has reported the widget under the cursor since M4 and
  `WidgetState::hovered` has existed just as long, and no application ever connected the two, so
  nothing in this system had ever responded to a pointer that was merely *over* it.
  `Router::hovered_key` is what an application asks, and the distinction is load-bearing:
  `inside` is a **diff-tree id** and `.key(…)` is the application's own numbering, so comparing
  one to the other compiles and gives a stable wrong answer.

  A path a theme names is resolved in the *application's* namespace, so whether it loads is not
  something the shell could have checked when it parsed the file — an unloadable path falls back
  to the built-in face for that role and says so on the console, which is the same stance the
  schema takes on every other unreadable value.
- **Accessibility.** No accessible tree, no screen-reader surface. Worth stating plainly as
  a gap rather than leaving it unmentioned; retrofitting one is substantially harder than
  designing it in, and this is a deliberate deferral rather than an oversight.
- **Text input methods, bidirectional text, complex shaping.** `libinput`'s keymap is US-only,
  with no dead keys and no compose sequences. The whole text stack has one milestone's worth of
  capability; the toolkit does not get ahead of it.

  (This said "and `libdraw`'s font is a bitmap", written the day before `libdraw` grew a real
  TrueType rasteriser. Glyphs are `ab_glyph` at any size, from a font read off the root
  filesystem at runtime; what the text stack still lacks is *shaping* — ligatures, bidi,
  combining marks — which is a different thing from a rasteriser and is the thing this bullet
  defers.)
- **Subscriptions / async effects.** Iced's model for timers and streams. This system has a
  notification queue that would serve, but nothing needs it until an application wants to
  react to something other than input.
- **Scrolling containers.** The terminal's scrollback is the `custom` grid's own business;
  a general scroll viewport is a different widget with clipping and virtualisation
  questions. Trigger was "the file browser" — **which landed in M10 Part B (2026-08-31) and did
  not fire it**: `nxfiles`' content is `list_view`s — the listing, and since M14 Part D a sidebar
  beside it — each carrying its own scrolling, so
  nothing needed a container that scrolls. The trigger stands, narrowed to what would actually
  produce one: **chrome that must stay put while content moves under it** — a path strip beside a
  scrolling pane, or the editor's gutter.
- **A tab strip** — *here since M12 Part D*, and in all three applications since M14 Part B.
  §8's rule is that a widget exists because an application needed it; two wanted this one at
  once, which clears that bar rather than being it. The terminal was not one of them and grew
  tabs two milestones later, against the widget unchanged — which is the useful half of the
  story: a widget built for two consumers took a third with no argument.
  `tab_strip` gives every tab a **fixed** width, because tabs that shared the strip out would move
  each other whenever one opened — the tab a person is reaching for sliding away as they reach.
  Enough of them run off the end: `TODO(tab-overflow)`, whose fix is the scrolling container
  deferred above.

  **A tab's key is an element key**, and that matters: `Router::hovered_key` reports the nearest
  keyed ancestor across the whole window, so applications number their tabs from a base above
  their chrome's keys rather than colliding with them.

  **The strip is the design's since the refresh's Part H**: 30 pixels on `face_hover` with a rule
  along the bottom, tabs 24 tall inset 6 from the left and 1 apart, rounded at the *top* only —
  two layers, a rounded fill and a square one below the curve, because the toolkit has no
  per-corner radius. The current tab is filled with the window's own ground and drawn over that
  rule, so it runs into the content below; the others have no face at all and their labels are
  dim. A `+` follows the last tab, and a caller may put a window's own controls in a right-hand
  slot — both through `TabExtras`, which keeps two optional things out of the argument list.

  **The current tab is outlined in `border` on three sides and open on the fourth** (added after
  Part K), the design's `1px solid var(--line)` with its bottom edge in the ground. Without it
  the current tab was the window's white on a strip one shade off white — the one tab a person
  most needs to find was the hardest to see. Two faces again rather than a stroked outline,
  since `Outline` is square: the tab's shape in `border`, then in the ground inset a pixel on
  three sides with a curve a pixel tighter, as a CSS border's is.

  **A tab's `×` has a key of its own** — `tab_close_key(tab)`, the tab's key with
  `TAB_CLOSE_BIT` (bit 60) set — so hover can tell it apart from the tab around it, and it lights
  on a `face_pressed` square with its glyph in full ink. **The label carries its tab's key**:
  the diff wants a container's children all keyed or none, and giving the label the tab's own
  key keeps "the pointer is over this tab" meaning what it did, while `locate` and `find_by_key`
  walk outside-in and still find the whole tab first. A key repeated at a different depth is
  legal — the diff forbids duplicates only among siblings — and both halves are tested through
  the real router. **A caller's tab keys must leave bit 60 clear** — `Tab::key` says so, since a
  key that sets it collides with its own close box and the diff refuses the frame; every
  application numbers from `1 << 62` or `1 << 63` and has a test saying so against the toolkit's
  constant. **The `+` goes to full ink on hover**, the design's own treatment of it, with no face.
- **Columns in a list** — *here since the desktop refresh's Part I*, because the browser's
  listing is a name and three facts about it where every other list in the system is a name. A
  `ListRow` carries trailing `cells` and an optional `swatch`; `list_view` takes the column
  widths and their alignment. **A row with neither is exactly what it was** — one padded label,
  with no row wrapper around it — so a window list and a launcher's results pay nothing for a
  feature they do not use.

  **The name flexes and the columns are fixed**, which is the same argument `TAB_W` makes: a
  long name is what gets cut short, never a size or a date, and columns that shared the width
  out would move under each other as a listing changed. `list_header` draws the headings from
  the same spec and with the rows' own insets — **and gives up the scrollbar's width when the
  list scrolls**, which a caller asks `list_scrolls`. Without that the two *did* drift: a list
  long enough to overflow put its rows beside a bar and every column sat twelve pixels left of
  its heading, which is most real directories (PR #320 review).

  **`ListState::selected` is a row position**, and an application that keeps an index into
  something else — the browser keeps one into its unfiltered listing — has to translate at this
  boundary. `list_view` highlights by position and clamps against the rows it was given, so an
  index from another space is read as a position and the highlight stops naming the thing the
  application thinks is selected.

- **Multi-window applications** — *here since M12 Part A*, for the windows an application opens
  **beside** its main one. The trigger fired exactly as written: `nxedit` asks before discarding
  an unsaved buffer, and it asks in a real `Role::Dialog` window rather than in a `stack` overlay.
  One `App` still drives it — a dialog's button produces the same `Msg` type the main window's do
  — and what is per-*window* rather than per-application moved into
  [`libui::window::Child`](../../userspace/libui/src/window.rs): the compositor's id, the size,
  the diff `Tree`, the `Router`, the `BufferPool` and the scratch framebuffer, with
  `open`/`present`/`route`/`close` over them.

  **It is not new mechanism.** `nxterm` had grown that struct for its menu in M6 Part C3, and an
  editor's confirmation wanted the same six fields; two consumers is when a helper goes down a
  layer (`userspace/CLAUDE.md`). What went down with it was what that struct had learned — that a
  child window must be destroyed on any partial failure of its own creation, because a
  *configured* window that never commits is an invisible focus candidate that eats every
  keystroke, and that presenting must be gated on the diff or a third commit blocks in `acquire`
  inside the render half of a loop that then stops pumping anything else.

  **While a gesture is in progress, a `Child` reports the hover its *tree* was built with**, not
  the one the pointer is over — a correctness rule rather than a nicety (M12 Parts B and D).
  `Router` records a capture as a **tree id**, and an id survives only while its node does:
  `reconcile` treats a node of a different kind as new and rebuilds everything under it, keys
  included. So a frame presented between a press and its release can re-identify the captured
  node, after which `path_to_id` finds nothing and the click is silently lost.

  **Since 2026-09-04 the capture is the node carrying the handler** rather than the deepest one
  under the cursor (§8.2), so the common case — a `menu_item` or `button` growing layers when
  hovered — survives that repaint on the router's own account. This rule now covers the rest: a
  hover change that reshapes an **ancestor** of the handler rebuilds it too. It is belt and
  braces, and its end-to-end host coverage was deliberately reduced when the router fix landed;
  `window.rs`'s `the_presented_hover_is_what_a_gesture_sees_while_it_is_held` says what is pinned
  and what is not.

  Part B froze the hover from the press onwards and that was too late: the motion that brings the
  pointer onto a widget usually arrives in the **same batch** as the press, so the live hover has
  already moved while the tree still holds the old one. `Child` keeps both values and answers with
  the shown one under a grab; `Router::grabbed` is published so a main window's loop can follow the
  same rule. Such a loop needs **both** halves: hold the resample until after a batch is drained,
  *and* refuse to apply it while a grab is still held. Deferring alone only moves the bug one drain
  later, because the motion that opened the gesture has already sampled the new hover.

  **A `Child` is any window a client owns**, in any role — which is not what it was until M14 Part
  B, and the change is worth stating precisely because the old restriction was load-bearing rather
  than fussy. It was the two *parented* roles only, `popup` and `dialog`, the pair the compositor's
  `parent_of` matches and the spec calls "transient, parented"; its size was fixed at creation and
  measured from its tree, so a tree containing a `dock` was refused, `Dock` having no natural size.
  Both restrictions existed for one reason: such a window could never answer a `Configure`, and a
  `normal` that ignored every resize a manager asked of it — silently, since declining is legal —
  is worse than one that cannot be created.

  **`open_sized` and `resize` are what answer that**, so the check went rather than the reason for
  it. A top-level takes the size its application asks for instead of measuring one, and `resize`
  reallocates the compose buffer and throws the retained tree away. The pool is *kept*:
  `BufferPool::acquire` is handed the size every frame, and building a second pool is rejected by
  a compositor still holding the first's buffers.

  **A main window's loop is still each application's own**, and always will be: it owns the
  `sys_wait`, it must answer `Configure` by reallocating everything a
  `Child` holds, and `nxterm`'s paints a `custom` grid whose damage feeds `libterm`. Trigger: the
  next part that touches both applications' main loops. **That happened in M14 Part B**, and all
  three main windows are `Child`s now: `open_sized` takes a size instead of measuring one,
  `resize` answers a `Configure`, `present_laid_out` lets a window keep the layout its menu
  anchors are read from, and `present_custom` reaches the escape hatch — `nxterm`'s grid is a
  `custom` node whose damage no diff can see.

  **The desktop shell's bars and menus are `Child`s too since the desktop refresh's Part C**, which
  added two things. A *popup* resizes itself — the Applications menu, narrowing as you type —
  through the same `resize`, since a popup is never configured and a commit of a buffer of a new
  size is what sets a window's bounds. And `create_sized` makes a window **without** its first
  frame, for the bottom bar, which the compositor docks at the origin until the shell can place it:
  it refuses every role but a panel, because an undrawn focusable window is the invisible focus
  thief `open_sized` draws at once to avoid.

  **This is also the one thing in this crate that is not a function of values.** `libui` gained a
  `libsurface` dependency for it, which the layering in §10 always allowed and nothing had needed.
  Nothing else here can reach a syscall, and that is the property to protect.

  **And a confirmation's *frame* is here too**, since M12 Part B: `dialog_frame` plus the
  `DIALOG_*` metrics and the four aim points derived from them. A dialog is fixed-size rather than
  measured — a gate presses its buttons and aims from the origin a shell logs, so buttons that
  resized with the question would move under it — and the wrapper is also what lets the tree be a
  `Child` at all, since `Dock` measures as everything it is offered and a tree containing one has
  no natural size. It moved down when `nxfiles` grew the second confirmation: two applications
  deriving the same four numbers would have given `check-login` two tables to keep in step, which
  is the shape that goes wrong silently. Keys stay the caller's, for the reason `window_frame`
  invents none.

---

## 12. How it was built, and what building it changed

Milestone 4 of [`display-arm-plan.md`](../planning/display-arm-plan.md), in three parts, all
landed by 2026-08-11:

- **Part A** — `Element`, the keyed diff (§3, §4), layout (§5), and painting with per-buffer
  damage (§6): pure and host-tested throughout. The crate rename (§10) landed here because
  everything after it imports the new names, and so did the **user stack going 32 KiB →
  8 MiB with a guard gap**, a filed deferral this milestone triggered — a toolkit is
  recursive by construction, and the stack is demand-paged so the size costs address space
  rather than memory.
- **Part B** — event routing: pointer capture, widget focus and traversal, key bubbling (§7),
  plus §9.1's focus record, without which the second focus concept had no source.
- **Part C** — the widget set (§8), real TrueType glyphs, §9.2 key repeat and §9.3 the cursor,
  and the font on the root filesystem.

**Four places where the code diverged from this document, and the code won.** Recorded here
because a reader comparing the two should know which corrections are already applied:

- **`Element::on_key` returns `Option<Msg>`**, not `Msg`. §7.2's motivating example —
  unhandled keys reaching the menu — was unreachable with a non-optional return, because
  having a handler *meant* handling.
- **Widget focus is an id, not a path.** A path breaks under exactly the reordering that keys
  exist to survive. This document predates `Widget::id`, which Part A added.
- **The compositor's `ENTER`/`LEAVE` are inputs to the router, not events it forwards.** Its
  crossings are about windows and the toolkit's are about widgets; forwarding both handed a
  widget two enters.
- **Damage accumulates per buffer**, and §6.2 described that without saying which frame's
  damage a newly-released buffer is charged.

**The gate.** `cargo xtask check-input` injects a keystroke and a click and asserts both reach
a *widget* through `route.rs`; `cargo xtask check-display` renders `libui::reference` on the
host and compares it against the guest's screen pixel for pixel. That second gate found a
defect on its first run — `Node::Fill` measured to the whole available space, so the first
widget in a `Row` took it all and its siblings got none — which every widget test had missed
by laying one widget into a rectangle of its own.
