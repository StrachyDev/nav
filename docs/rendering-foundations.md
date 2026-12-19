# Rendering foundations

This document records the rendering invariants Nav should follow. When a page
looks wrong, prefer encoding the relevant spec rule and a reduced regression
test over adding a visual one-off fix.

## Source of truth

- CSS 2.1 visual formatting model (normal flow, floats, BFC, margin collapsing):
  https://www.w3.org/TR/CSS21/visuren.html
- CSS 2.1 Appendix E painting order:
  https://www.w3.org/TR/CSS21/zindex.html
- CSS Display (formatting contexts/display): https://www.w3.org/TR/css-display-3/
- CSS 2.1 / CSS Sizing (width/height/min/max/replaced sizing):
  https://www.w3.org/TR/CSS21/visudet.html
  https://www.w3.org/TR/css-sizing-3/
- CSS Images (replaced image sizing): https://www.w3.org/TR/css-images-3/
- CSS Tables: https://www.w3.org/TR/css-tables-3/

## Current invariants

- **Painting order (approximate, Appendix E):** in-flow non-positioned blocks
  paint before non-positioned floats, which paint before positioned content.
  Nav currently paints each box subtree atomically, so this is an
  approximation; full phase separation (block backgrounds/borders, floats,
  inline/replaced content) is the target.
- **Floats:** in-flow block borders/backgrounds must not visually cover floats
  placed earlier in the same formatting context.
- **Replaced sizing:** images must respect CSS sizing rules (`width`, `height`,
  `max-width`, `min-width`, aspect ratio) and presentational attributes as
  author-level hints, not raw intrinsic pixels when constrained.
- **Generated resources:** load CSS-referenced resources that are actually used
  by computed styles; treat network failures as transient where safe and avoid
  request bursts that trigger rate limiting.

## Workflow

1. Reproduce on a real page.
2. Reduce to a minimal HTML/CSS case.
3. Identify the spec rule that defines the expected result.
4. Implement the rule in layout/paint/style.
5. Keep the reduced case as a regression test.
