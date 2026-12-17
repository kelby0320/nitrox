# blitz-dom 0.3.0-beta.7, vendored with our change

This directory is **blitz-dom 0.3.0-beta.7 as crates.io published it**, then each change below as
a commit of its own. Phase 9 Part F of Nitrox's plan says why it is vendored, and the decision
log's entry of 2026-12-17.

- **The published crate**: `blitz-dom-0.3.0-beta.7.crate`, 325,034 bytes, SHA-256
  `6ea79505496cf8419bf0e6709dbc7fc6a937d8740f432bb0f6f861e09cda4182`, the value crates.io's API
  and `ports/Cargo.lock` both give. Its `.cargo_vcs_info.json` names upstream's commit `ac352743`.
- **Every file of it is here, unchanged but by the commits below.** `git log -p --
  third_party/blitz-dom` shows each change.
- **It publishes no licence file.** The texts the image ships are in `assets/licenses/blitz-dom`.

| Change | The test |
|---|---|
| **A table's anonymous rows and cells, and its captions**, in `src/layout/table.rs`, `construct.rs` and `mod.rs`, and `assets/default.css`. Blitz dropped every child of a table that was not a row group, a row or a cell, text and images among them (upstream's issue 1430), and every caption. Now the walk of a table, a row group and a row wraps each run of children that do not belong there in an anonymous cell, and at a table or a row group a run of those and of cells in an anonymous row, as CSS 2.1 § 17.2.1 says: anonymous blocks styled by Stylo's `::-servo-anonymous-table-row` and `-cell`, which two user-agent rules make a row and a cell, and freed at the table's next construction. White space between cells makes none; a hidden or positioned child joins the run it is in; a `display: contents` box's children are taken in its place. An anonymous cell gives the collapsed borders model no border. A caption is laid out after the grid, across the table, above or below the rows, the table growing by its height, a height the table is given holding it; a positioned box in a caption, or in a row below one, is placed where it would have been. Where it differs from CSS: it is inside the table's border in the separated model, its margins are not applied, and its longest word does not widen the table. Upstream's pull requests 781, 783 and 786, open since August, wrap loose children too, and leave captions out | `libpage`'s host tests (`ports/libpage/src/tests.rs`): `a_table_boxs_loose_children_are_drawn`, `a_run_shares_one_cell_and_a_real_cell_ends_it`, `a_caption_sits_on_its_side_and_never_widens_its_table`, `a_tables_caption_is_above_its_rows_and_its_borders_around_them`, `a_height_given_a_table_holds_its_captions`, `a_positioned_box_in_a_caption_or_below_one_is_placed` and `a_table_rebuilt_keeps_no_earlier_anonymous_box`; each of the change's 22 parts reverted alone fails one |
