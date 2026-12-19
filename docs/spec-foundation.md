# Nav rendering specification foundation

This document defines the formal rules Nav should implement. It is the source of
truth for audits and refactors. When behavior is unclear, resolve it by:

1. Identify the spec rule that applies.
2. Reduce to a minimal case.
3. Implement the rule at the correct stage.
4. Lock it with a regression test.

Primary normative references:

- HTML: https://html.spec.whatwg.org/
- CSS Cascade: https://www.w3.org/TR/css-cascade-5/
- CSS Display: https://www.w3.org/TR/css-display-3/
- CSS 2.2 / 2.1 visual formatting model: https://www.w3.org/TR/CSS22/visuren.html
- CSS 2.1 painting order (Appendix E): https://www.w3.org/TR/CSS22/zindex.html
- CSS Box Model: https://www.w3.org/TR/css-box-3/
- CSS Sizing: https://www.w3.org/TR/css-sizing-3/
- CSS Images (replaced sizing/object-fit): https://www.w3.org/TR/css-images-3/
- CSS Values & Units: https://www.w3.org/TR/css-values-4/
- CSS Positioned Layout: https://www.w3.org/TR/css-position-3/
- CSS Inline Layout / text: https://www.w3.org/TR/css-inline-3/
- CSS Text: https://www.w3.org/TR/css-text-3/
- CSS Flexbox: https://www.w3.org/TR/css-flexbox-1/
- CSS Grid: https://www.w3.org/TR/css-grid-2/
- CSS Tables: https://www.w3.org/TR/css-tables-3/
- CSS Backgrounds/Borders: https://www.w3.org/TR/css-backgrounds-3/
- CSS Overflow: https://www.w3.org/TR/css-overflow-3/
- Selectors: https://www.w3.org/TR/selectors-4/
- Media Queries: https://www.w3.org/TR/mediaqueries-5/

The implementation may be incomplete, but incomplete behavior must be explicit
(`TODO(spec:...)` / unsupported path) and never silently "best effort" in a way
that breaks invariants.

## 0. Global invariants

These apply everywhere.

- **Determinism:** same `(DOM, stylesheets, resources, viewport, fonts, prefs)`
  => same style/layout/paint output.
- **Stage separation:** each stage has typed inputs/outputs and no backward
  dependency.
  - Parse: bytes/string -> DOM.
  - Cascade: DOM + stylesheets + media + interaction + fonts? -> computed styles.
  - Box/layout: DOM + computed styles + resources + viewport/text metrics -> layout tree.
  - Paint: layout tree + scroll state + resources -> display list.
- **No hidden global state.** Environment inputs (viewport, dark mode, scroll,
  interaction state, base URL, resource map) are explicit parameters.
- **Spec ownership:** every non-trivial decision names a spec rule. If no spec
  rule exists, define a local rule and mark it as Nav policy.
- **Total handling of enums:** use exhaustive `match` on CSS/DOM enums. Adding a
  variant must fail to compile until handled.
- **Graceful unsupported behavior:** unsupported feature => deterministic
  fallback; never panic on web content.

Rust enforcement:

- Newtype IDs (`NodeId`, `BoxId`, style ids) prevent mixing arenas.
- Stage-specific structs (`ComputedStyle`, `LayoutBox`, `DisplayItem`) prevent
  cross-stage field reuse.
- `enum` for closed sets (`Display`, `Position`, `FloatSide`, `Dimension`,
  `BoxKind`).
- `Option<T>` only for truly absent values; avoid sentinel meanings unless named.
- Pure functions per stage; mutation localized to builders.

## 1. DOM / HTML

### Contract

Input: HTML bytes/text.
Output: DOM tree with elements, attributes, text, comments, doctype.

Invariants:

- Tree is well-formed (single parent, sibling links consistent, root exists).
- Element names/attributes follow parser normalization rules.
- Attribute lookup is by name (and namespace where relevant).
- `img src`/presentational attributes are data, not layout decisions.

Responsibilities:

- Parse HTML into nodes/attributes (`nav-html`).
- Provide stable node identity and traversal (`nav-dom`).
- Do not compute CSS or layout in DOM.

Audit checks:

- Namespace handling for HTML/SVG/MathML attributes.
- Attribute case normalization matches HTML parsing.
- No layout/style logic reads from parser-only transient state.

## 2. Cascade / computed style

### Contract

Input: DOM + UA stylesheet + author stylesheets + inline style + presentational
hints + media environment + interaction state.
Output: `ComputedStyle` per node (and pseudo-elements when generated).

### Cascade order (CSS Cascade)

For each declaration, compute priority key:

1. Origin/importance bucket (normal): `UserAgent < AuthorPresentational < Author < AuthorImportant < UserAgentImportant` (adapt to supported buckets).
2. Context/layer (if added): explicit layer order.
3. Specificity.
4. Source order.

Presentational hints:

- Treated as author-level normal declarations with specificity 0 and source
  order before author stylesheets (CSS Cascade / HTML presentational hints).
- They lose to any real author declaration.

Inheritance:

- `ComputedStyle::inherited_from(parent)` copies inherited properties only.
- Non-inherited properties reset to initial.
- Root element has no parent style; use initial.

Value computation:

- Resolve relative units in a defined order:
  - `font-size` first (depends on parent/root font size).
  - `line-height`, `letter-spacing`, etc. after used font size.
  - `rem` uses root font size.
  - `em`/`%` font-size uses parent font size.
- `currentColor` resolves to computed color.
- `var()` substitution happens with custom properties available before
  non-custom declarations that reference them.

Pseudo-elements:

- `::before/::after` generate only when `content` computes to a value that
  generates a box (not `normal`/`none`).
- Pseudo style inherits from originating element unless property says otherwise.

Rust enforcement:

- `Origin` enum encodes cascade buckets.
- `Priority` is a single sortable key.
- `Declaration` enum is exhaustive in `apply`.
- Presentational hints are produced by a dedicated function
  (`presentational_hints`) returning typed declarations.

Audit checks:

- Every property has: parse, initial value, inheritance flag, apply, used-value
  handling.
- Shorthand expansion is explicit and ordered.
- No property is parsed but silently ignored without TODO.
- Presentational hints only for elements/attributes defined by HTML.

## 3. Box generation and display

### Contract

Input: DOM node + computed style.
Output: layout box kind/tree (or no box).

Rules:

- `display:none` => no box and no descendants (except special cases not yet
  supported).
- Text nodes => text boxes in inline formatting context.
- `display` determines outer/inner display type:
  - block/inline/inline-block
  - flex/inline-flex
  - grid/inline-grid
  - table/inline-table/table-row/...
  - replaced element (`img`) behavior

Anonymous boxes:

- Create anonymous block/inline/table boxes only where CSS requires.
- Anonymous boxes inherit/copy style as required by spec; mark them explicitly.

Rust enforcement:

- `BoxKind` closed enum.
- Builder methods for anonymous boxes (`push_anonymous_block`, etc.).
- Distinguish replaced/non-replaced by constructor/kind, not ad hoc booleans.

Audit checks:

- Every `Display` variant maps to box construction.
- Inline containers with block children follow CSS anonymous block rules.
- Pseudo-elements generate boxes at the right position.

## 4. Formatting contexts and layout

A formatting context is a layout algorithm with local invariants.

### Common box model

For every box:

- Used margin/padding/border are resolved edges.
- `box-sizing` affects width/height interpretation.
- `width/height/min/max` constraints are applied consistently.
- Overconstrained cases resolved by spec (e.g. margin auto, replaced elements).

Invariants:

- `content.width >= 0`, `content.height >= 0` unless explicitly defined.
- Border/padding non-negative.
- Margin may be negative only where spec allows.

### Block formatting context (BFC)

Rules:

- Block boxes stack vertically.
- Vertical margins collapse only between adjoining in-flow block margins in the
  same BFC (with CSS 2.1 exceptions).
- BFC contains floats and prevents margin collapse through its boundary where
  specified.
- Floats reduce available line box width; `clear` moves below relevant floats.

### Inline formatting context (IFC)

Rules:

- Inline-level boxes are laid out into line boxes.
- Replaced inline elements (images) behave as atomic inline boxes.
- Baseline alignment uses font metrics / replaced element baseline rules.
- Whitespace collapsing depends on `white-space`.

### Floats

Rules:

- `float:left/right` removes box from normal flow and places it at line start/end.
- In-flow block boxes ignore float boxes for placement except line boxes shrink.
- Clearance inserts space above margin top as needed.

Interaction contract:

- Layout computes float exclusion rectangles.
- Line layout queries available width at y/height.
- Block formatting context roots / `clear` interact explicitly.

### Flex / Grid / Table

Rules:

- Each is a dedicated formatting context/algorithm.
- Do not mix ad hoc block logic into flex/grid/table except shared box model.
- Intrinsic sizing (`min-content`/`max-content`) must be defined per context.

### Positioned layout

Rules:

- `relative`: laid out in flow, then visually offset.
- `absolute`: out of flow, containing block from nearest positioned ancestor.
- `fixed`: containing block is viewport (Nav approximation documented).
- `sticky`: flow position kept; paint/hit-test offset applied by scroll.

Stacking:

- `z-index` applies only to positioned boxes and flex/grid items (as currently
  implemented; document/spec-check).
- Positioned descendants create painting-order obligations.

## 5. Replaced elements (images)

### Contract

Input: intrinsic image size (`Iw`, `Ih`), computed style, attributes mapped by
cascade, containing block.
Output: used content size and position.

Rules (simplified but spec-aligned):

- Presentational `width`/`height` attributes map to CSS width/height at
  presentational-hint priority.
- If both CSS width and height are auto, use intrinsic size (subject to max/min
  constraints and CSS Images rules).
- If one dimension is specified and other auto, preserve intrinsic aspect ratio.
- If both specified, use them (object-fit adjustments can be added later).
- `min-width/max-width/min-height/max-height` constrain used size; resolve
  over-constraint per CSS sizing rules.
- Replaced elements never overflow just because intrinsic size is large when
  constraints apply.

Rust enforcement:

- Central `layout_replaced`/sizing function returns a `UsedSize { width, height }`.
- All code paths that size images call the same function (inline/block/flex/grid
  intrinsic sizing).
- Avoid duplicating "if width auto use intrinsic width" in multiple places.

Audit checks:

- Intrinsic size, specified size, and constraints handled in one place.
- `max-width:100%` works for images in all formatting contexts.
- Width/height attributes do not override author CSS.

## 6. Painting

### Contract

Input: layout tree + scroll offsets + resources.
Output: display list in paint order.

### Painting order (target: CSS 2.1 Appendix E)

Within a stacking context/box, paint in phases:

1. Background/borders of root/element.
2. Block-level in-flow non-positioned descendants (background/border then content as defined).
3. Non-positioned floats.
4. In-flow inline-level and replaced content.
5. Positioned descendants by z-index/stacking context rules.

Current Nav approximation:

- Subtree-atomic painting per box.
- Floats raised above in-flow non-positioned blocks to avoid border-over-float bug.
- Must evolve toward phase-based painting for full correctness.

Invariants:

- Painting must not mutate layout.
- Scroll offset application is pure (copy/translate geometry).
- Clips/overflow are applied consistently.
- Images/text/controls draw within clipped/rounded areas as specified.

Rust enforcement:

- Separate paint phases as explicit functions/enums:
  `paint_block_backgrounds(...)`, `paint_floats(...)`, `paint_inlines(...)`,
  `paint_positioned(...)`.
- A `PaintPhase` enum for traversal mode avoids boolean soup.

Audit checks:

- No border of later in-flow block paints over earlier float.
- Inline text paints above floats in same block context.
- Stacking context creation points are explicit.

## 7. Resource loading

### Contract

Input: resolved URLs from DOM/computed styles.
Output: decoded images/fonts/stylesheets.

Invariants:

- Requests are deterministic and bounded.
- Only URLs actually needed by the rendered document are fetched (prefer used
  styles over declared styles).
- Failures are isolated: one resource failure does not fail the whole page.
- Network retries are bounded and only for transient failures.

Performance policy:

- Avoid loading dead CSS URLs not used by computed styles.
- Limit concurrency to avoid remote rate limits.
- Cache decoded resources where safe.

## 8. Interactions (must be handled explicitly)

| Interaction | Rule owner | Invariant |
|---|---|---|
| Float + in-flow block | layout + paint | block border/background does not cover float; line boxes avoid float exclusions |
| Float + inline content | layout/paint | inline content wraps around floats and paints above float background in normal case |
| `position:relative` + paint | paint/hit test | visual offset only; layout geometry remains flow position |
| `position:sticky/fixed` + scroll | paint/hit test | translated by scroll using containing block/viewport rules |
| Replaced size + constraints | layout sizing | same result in block/inline/flex/grid intrinsic measurement |
| Presentational attrs + author CSS | cascade | author CSS always wins over presentational hints |
| `overflow` clip + rounded corners | paint | clip and clip radius are consistent |
| table cell width + replaced child | table + replaced sizing | cell/content widths use same sizing rules |

## 9. Audit procedure

For each bug or feature:

1. Write observed behavior and expected behavior.
2. Name spec section.
3. Create minimal reproducible HTML/CSS.
4. Add failing test in the right crate (`nav-css`, `nav-layout`, `nav-paint`, ...).
5. Fix the rule in the owning stage.
6. Re-run focused tests, then broader crate tests.

Audit passes to run:

- **Cascade audit:** every `Declaration` variant parsed/applied/inherited/initial.
- **Layout audit:** every `BoxKind`/`Display` has sizing + placement path.
- **Paint audit:** every `BoxKind`/`Display` paints or is intentionally ignored.
- **Replaced sizing audit:** one sizing function used by all contexts.
- **Resource audit:** only used resources fetched; failures bounded.

## 10. Immediate backlog (from current known issues)

- [ ] Replace subtree-atomic paint approximation with Appendix E phase painting.
- [ ] Centralize replaced-element sizing across inline/block/flex/grid/intrinsic paths.
- [ ] Add reduced regression tests for float + border + inline content painting order.
- [ ] Add reduced regression test for `img width/height` attributes constrained by container/max-width.
- [ ] Audit presentational attribute mapping coverage (img/table/td/th/col/canvas/video/embed/object/iframe).
- [ ] Continue Wikipedia FR page as integration target, but only after reduced cases pass.
