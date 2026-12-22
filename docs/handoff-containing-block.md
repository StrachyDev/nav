# Handoff: layout/compat next steps (P0)

State for continuing on another machine.

## Current state
- Branch: `html_css`
- HEAD: see `git log --oneline -5` (containing-block/% work landed after this file was first created)
- Local stash exists (untouched): `stash@{0}: On html_css: wip-blocking-changes`
- Rule: **1 commit per task, 1 task per commit**. Spec-driven/TDD: `spec rule -> reduced case -> test -> fix -> matrix` (`docs/spec-foundation.md`, `docs/tdd-matrix.md`).

## Landed since initial handoff
- `1a639b9` Add definite containing-block plumbing for percent layout (ContainingBlock + height_definite; Q/H/L/S green)
- `b1ae15e` Propagate containing-block definiteness to inline-block and table layout
- `317a0f1` Use flex item content box as containing block for flex children
- `f23f941` Propagate definite containing block through flex layout
- `32a711e` / `41d9539` Resolve percent heights against definite grid row tracks / fr rows
- `a4fb345` Add WPT/spec mapping notes for percentage layout work

Green oracles now include: margin/padding %, auto-width block fill, % height auto when CB height indefinite (R), % height resolves when CB height definite for normal block/replaced (Q/H), abspos % insets/size resolve against positioned ancestor padding box (L/S), replaced abspos no-stretch cases (O/P), flex/grid replaced sizing cases.

## P0 remaining (priority)
1. **Containing block / % resolution audit (finish model)**
   - Verify/audit remaining call sites for definiteness propagation (flex/grid/table/inline-block/abspos/float contexts/root/viewport special cases).
   - Keep one source of truth; avoid `height > 0` heuristics.
   - Add reduced tests only where a real gap is found; update `docs/tdd-matrix.md` / `docs/to-do-now.md`.
2. **Replaced sizing audit** (P0 92%)
   - Confirm all replaced sizing/measurement paths use `replaced.rs` central logic; check abspos shrink-to-fit and remaining call sites.
3. **Wikipedia 1126px geometry bug** (P0)
   - Simple reduced case passes (`wikipedia_1126_float_heading_reduced_case`) but real page still off.
   - Derive a faithful reduced case from Firefox measurements (user cannot produce reduced case):
     - viewport 1126.2, `https://fr.wikipedia.org/wiki/Rust_(langage)`
     - heading "Histoire": `x:264 y:206.4166717529297 w:635.5999755859375 h:49.84999084472656 margin-top:6`
     - float/infobox: `float:right x:914 y:-419.58331298828125 w:294 h:889.2833251953125`
     - previous block `#mwew`: `x:264 y:138.4166717529297 w:944 h:52 margin-bottom:16`
     - containing block `#mwgg`: `w:944 h:1277.1`
   - Likely missing structural/CSS-context piece (clear/BFC/overflow/margins/positioning/float interaction), not the simple heading-after-block case.

## Useful commands
```bash
cargo test -p nav-layout --test layout replaced_
cargo test -p nav-layout --test layout percent_height
cargo test -p nav-layout --test layout absolute_percent
cargo test -p nav-layout --test layout wikipedia_1126
cargo test -p nav-css
```

## Compatibility snapshot (honest)
- **Good/foundation green:** block/inline flow basics, margin collapsing core cases, floats/clear/BFC/flow-root, line wrapping + nowrap/br, replaced-element central sizing with min/max/aspect-ratio cases, definite-CB % height + abspos % resolution for covered cases, basic table layout / % cell width / border-collapse parsing, paint ordering for key block/float/inline cases.
- **Partial / still risky:** paint phases not fully CSS2.1 Appendix E (stacking/positioned/z-index/inline-over-float same-block gaps), table model incomplete (border-collapse layout/paint, border-spacing, anonymous boxes, baseline), positioned layout/stacking incomplete, many CSS properties/selectors/UA defaults missing, font/text metrics differences, no full dynamic browser behavior.
- **Real-page target:** Wikipedia Rust page not yet structurally faithful at 1126px (known geometry mismatch around float/heading/infobox); broad web compatibility is still early-foundation, not “site-compatible”.
