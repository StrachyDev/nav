# Handoff: layout/compat next steps (P0)

State for continuing on another machine.

## Current state
- Branch: `html_css`
- HEAD: `92072b1` (see `git log --oneline -5`)
- Local stash exists (untouched): `stash@{0}: On html_css: wip-blocking-changes`
- Rule: **1 commit per task, 1 task per commit**. Spec-driven/TDD: `spec rule -> reduced case -> test -> fix -> matrix` (`docs/spec-foundation.md`, `docs/tdd-matrix.md`).

## Landed (recent, relevant)
- `1a639b9`..`a4fb345`: definite containing-block plumbing/propagation, percent-height/flex/grid cases, WPT mapping.
- `830dc82` docs handoff refresh.
- `1f773e7` format layout containing-block code.
- `4c41906` Wikipedia-derived float intrusion layout regressions (reduced cases pass; did not reproduce real page bug).
- `f8145a6` resolve root percent heights against viewport.
- `21a5ad9` handle percent margins in CLI style formatting.
- `b744410` fix document scroll height for overflowing root-sized pages.
- `92072b1` fix grid row sizing: spanning item over min-content + 1fr rows no longer inflates min-content rows.

## P0 remaining (priority)
1. **Wikipedia 1126px geometry bug** (`docs/to-do-now.md`, still open)
   - Real local repro: `examples/rust.html` rendered with `cargo run -p nav-cli --bin nav -- examples/rust.html --width 1126 --height 800 --out /tmp/rust.ppm --timings`.
   - Invalidated hypothesis: lead `section#mwAQ` does **not** establish a BFC containing the infobox float (float escapes; section ends ~1431, float ends ~1434).
   - Fixed symptom contributor: grid row-span distribution inflated Vector `mw-body` toolbar row (`min-content` row got ~133px instead of 20px). After `92072b1` (pinned appearance): toolbar `(264,163.65) 794x20`, content `(264,183.65)`, `Histoire` `(264,1112.65)` (was `1447.05`).
   - Remaining gap: Firefox oracle (user-provided) is `Histoire x:264 y:206.4167 w:635.6 h:49.85` at 1126.2 width, with `#mwgg w:944` and infobox float `x:914 y:-419.58 w:294 h:889.28`. That oracle corresponds to **appearance unpinned** (`clientpref-0`) width (~944px content). On this saved HTML (appearance pinned, `clientpref-1`) nav gives 794px content / lead section 881px, which is geometrically plausible.
   - Unpinned check (same HTML, class switched to `clientpref-0`, CSS paths fixed): layout no longer breaks, but `mw-body` grid still yields 818px content; `columnEnd` is at `x=1082 w=0` yet first column does not expand to ~948px (`minmax(0,59.25rem)`). `Histoire` becomes `y=1034.65`.
   - Next TDD step: reduced case for CSS Grid track sizing where `minmax(0,59.25rem) min-content` + empty/zero min-content second column should give first column 948px in a 1038px container; fix central grid sizing, then re-measure Wikipedia unpinned against Firefox oracle.
2. **Containing block / % resolution audit (finish model)**
   - Verify/audit remaining call sites for definiteness propagation (flex/grid/table/inline-block/abspos/float/root/viewport special cases). Keep one source of truth; avoid `height > 0` heuristics.
3. **Replaced sizing audit** (P0 92%)
   - Confirm all replaced sizing/measurement paths use `replaced.rs` central logic; check abspos shrink-to-fit and remaining call sites.

## Useful commands
```bash
cargo test -p nav-layout --test layout grid
cargo test -p nav-layout --test layout wikipedia_1126
cargo test -p nav-layout --test layout replaced_
cargo test -p nav-layout --test layout percent_height
cargo run -p nav-cli --bin nav -- examples/rust.html --width 1126 --height 800 --out /tmp/rust.ppm --timings
```

## Compatibility snapshot (honest)
- **Good/foundation green:** block/inline flow basics, margin collapsing core cases, floats/clear/BFC/flow-root, line wrapping + nowrap/br, replaced-element central sizing with min/max/aspect-ratio cases, definite-CB % height + abspos % resolution for covered cases, basic table layout / % cell width / border-collapse parsing, grid row sizing for spanned min-content+fr rows.
- **Partial / still risky:** paint phases not fully CSS2.1 Appendix E (stacking/positioned/z-index/inline-over-float same-block gaps), table model incomplete (border-collapse layout/paint, border-spacing, anonymous boxes, baseline), positioned layout/stacking incomplete, grid track sizing edge cases (minmax + empty min-content column) suspected, many CSS properties/selectors/UA defaults missing, font/text metrics differences.
- **Real-page target:** Wikipedia Rust page improved but not structurally faithful at 1126px; Histoire still far below Firefox oracle pending grid/width sizing fix and oracle-state alignment.
