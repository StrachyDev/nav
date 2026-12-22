# Handoff: containing block / % resolution (P0)

State for continuing on another machine.

## Current state
- Branch: `html_css`
- HEAD: `45eda0b` (clean working tree at handoff time)
- Local stash exists (untouched): `stash@{0}: On html_css: wip-blocking-changes`
- Rule: **1 commit per task, 1 task per commit**. Spec-driven/TDD: `spec rule -> reduced case -> test -> fix -> matrix` (see `docs/spec-foundation.md`, `docs/tdd-matrix.md`).

## Completed (green)
- Margin % represented (`MarginValue::Percent`), parsed, resolved via `Margins::resolve` / `UsedEdges::from_style`; layout uses `style.margin.resolve(containing_width)`.
- Replaced-element sizing/layout centralized in `crates/nav-layout/src/tree/replaced.rs`; flex passes definite sizes through central path.
- Firefox-verified oracles green: padding %, margin %, auto-width block fill, replaced abspos auto-size does not stretch to opposite insets (O/P), % height treated as auto when containing-block height is indefinite (R), plus replaced sizing cases (D/E/G/I/J etc.).

## Next P0 task (do this next)
Implement explicit containing-block model + % resolution (definite height / abspos insets), per `docs/to-do-now.md`.

### Ignored oracle tests to unignore/fix (in order)
1. **Definite CB height for normal block % height (Q)**
   - `crates/nav-layout/tests/layout.rs`: `percent_height_resolves_against_definite_containing_block_height`
   - Oracle: container `width:300px;height:200px`; child `height:50%` => child content height `100`, container height `200`.
2. **Definite CB height for replaced % height (H)**
   - `replaced_percent_height_resolves_against_definite_containing_block_height`
   - Oracle: container `300x200`; replaced img intrinsic 100x50, `height:50%;width:auto` => img `200x100`.
3. **Abspos % left/top/width/height against positioned ancestor padding box (L)**
   - `absolute_percent_box_resolves_against_positioned_padding_box`
   - Oracle: positioned CB `width:400px;height:200px;padding:10px;border:5px;box-sizing:content-box` (padding box 420x220, origin +5/+5 from border box). Abspos `left:10%;top:10%;width:50%;height:25%` => x/y/w/h relative to padding-box origin = `42/22/210/55`.
4. **Abspos % bottom/right against positioned ancestor padding box (S)**
   - `absolute_percent_bottom_resolves_against_positioned_padding_box`
   - Oracle: same CB. Abspos `right:10%;bottom:10%;width:50px;height:20px` => x/y/w/h relative to padding-box origin = `328/178/50/20` (S y confirmed as 178).

Current known symptom before handoff: L failed as `left: 0.0 right: 55.0` (abspos % insets/sizes not resolved against padding box).

### Implementation notes
- Add an explicit containing-block representation (at least width, height, `height_definite`/equivalent) and plumb it through block/replaced/abspos layout. Avoid `height > 0` heuristics.
- Root/initial CB: width = viewport width; height indefinite for normal percent-height resolution (viewport percent-height special cases not needed for these tests).
- Definite CB height comes from a specified/resolved definite height (e.g. `height:<px>`; handle existing definite cases consistently). Percent heights resolve only when CB height is definite; otherwise `auto` (existing R/I behavior must remain).
- `replaced_content_size()` currently returns `None` for `Dimension::Percent/Calc/Math` height (TODO in `crates/nav-layout/src/tree/replaced.rs`). It needs the CB height + definite flag.
- `resolve_block_height()` / block sizing (`crates/nav-layout/src/tree/sizing.rs`, `crates/nav-layout/src/tree/block.rs`) need definite-CB-aware percent resolution.
- Abspos CB for absolute boxes is nearest positioned ancestor **padding box** (`positioned.rs::containing_block_for`); fixed uses viewport. Percent insets/sizes must resolve against that padding box. Keep static-position/auto-size behavior unchanged except where spec/oracle requires.
- Keep sizing centralized (no duplicated ad-hoc % logic in call sites).

### Useful commands
```bash
cargo test -p nav-layout --test layout percent_height_resolves_against_definite_containing_block_height -- --nocapture
cargo test -p nav-layout --test layout replaced_percent_height_resolves_against_definite_containing_block_height -- --nocapture
cargo test -p nav-layout --test layout absolute_percent_box_resolves_against_positioned_padding_box -- --nocapture
cargo test -p nav-layout --test layout absolute_percent_bottom_resolves_against_positioned_padding_box -- --nocapture
# quick regression
cargo test -p nav-layout --test layout replaced_
cargo test -p nav-css
```

## After P0 CB/% is green
- Update `docs/tdd-matrix.md` and `docs/to-do-now.md`, commit per task.
- Wikipedia 1126px issue: simple reduced case passes (`wikipedia_1126_float_heading_reduced_case`). Real page bug likely structural/DOM/CSS context. User cannot produce reduced case; derive it from measurements:
  - viewport 1126.2, `https://fr.wikipedia.org/wiki/Rust_(langage)`
  - heading "Histoire": `x:264 y:206.4166717529297 w:635.5999755859375 h:49.84999084472656 margin-top:6`
  - float/infobox: `float:right x:914 y:-419.58331298828125 w:294 h:889.2833251953125`
  - previous block `#mwew`: `x:264 y:138.4166717529297 w:944 h:52 margin-bottom:16`
  - containing block `#mwgg`: `w:944 h:1277.1`
  Add a faithful reduced case from these, then fix if red.

## Key files
- `docs/to-do-now.md`, `docs/tdd-matrix.md`
- `crates/nav-layout/src/tree/block.rs` (block layout/height/CB plumbing)
- `crates/nav-layout/src/tree/sizing.rs` (`resolve_block_height`, height limits)
- `crates/nav-layout/src/tree/replaced.rs` (replaced % height TODO)
- `crates/nav-layout/src/tree/positioned.rs` (`containing_block_for`, abspos layout)
- `crates/nav-layout/src/tree/mod.rs` (`UsedEdges` / shared types)
- `crates/nav-layout/src/tree/inline_flow.rs`, `inline_layout.rs`, `flex_layout.rs`, `grid_layout.rs`, `table_layout.rs` (call sites carrying containing info)
- `crates/nav-layout/tests/layout.rs` (oracles)
