# WPT / W3C mapping (working notes)

Goal: implement HTML/CSS behavior by spec rule and use WPT as the oracle source.
Workflow per case: **W3C spec rule -> WPT test (or reduced case derived from it) -> local failing test -> fix -> record**.

## Current focus: containing block + percentage sizing/positioning

### Green (local oracles, WPT/spec-aligned)

| Area | W3C spec | WPT (reference/source to port) | Local test | Status |
|---|---|---|---|---|
| Padding % resolves against containing block width (all sides) | CSS2.2 §8.4 | `css/CSS2/padding-padding-percent-*` (family) | `nav-layout/tests/layout.rs::percent_padding_resolves_against_containing_block_width` | green |
| Margin % resolves against containing block width | CSS2.2 §8.3 | `css/CSS2/margin-padding-clear/margin-percentage-*` (family) | `nav-layout/tests/layout.rs::percent_margin_resolves_against_containing_block_width` | green |
| Auto width block fills CB content width | CSS2.2 §10.3.3 | `css/CSS2/normal-flow/block-in-inline-*` / basic block flow | `nav-layout/tests/layout.rs::auto_width_block_fills_containing_block_content_width` | green |
| % height = auto when CB height is indefinite | CSS2.2 §10.5 | `css/CSS2/normal-flow/height-percentage-001.xht` (family) | `nav-layout/tests/layout.rs::percent_height_treated_as_auto_when_containing_block_height_indefinite` | green |
| % height resolves when CB height is definite (normal block) | CSS2.2 §10.5 | `css/CSS2/normal-flow/height-percentage-002.xht` (family) | `nav-layout/tests/layout.rs::percent_height_resolves_against_definite_containing_block_height` | green |
| Replaced % height resolves when CB height is definite | CSS2.2 §10.5 + CSS Images/Sizing | `css/css-sizing/percentage-height-*`, replaced sizing cases | `nav-layout/tests/layout.rs::replaced_percent_height_resolves_against_definite_containing_block_height` | green |
| Replaced % height auto when CB height is indefinite | CSS2.2 §10.5 | `css/css-sizing/percentage-height-in-flexbox.html` (related), sizing cases | `nav-layout/tests/layout.rs::replaced_percent_height_is_auto_when_containing_block_height_is_indefinite` | green |
| Abspos % insets/size resolve against positioned ancestor padding box | CSS2.2 §10.1/§10.3.7/§10.5/§10.6.4 | `css/CSS2/positioning/abspos-*percentage*` (family) | `nav-layout/tests/layout.rs::absolute_percent_box_resolves_against_positioned_padding_box` | green |
| Abspos % bottom/right resolve against positioned ancestor padding box | CSS2.2 §10.3.7/§10.6.4 | `css/CSS2/positioning/abspos-*` (family) | `nav-layout/tests/layout.rs::absolute_percent_bottom_resolves_against_positioned_padding_box` | green |

### Next WPT-sourced cases to port (priority)

1. **CSS2.2 §10.5 percentage height chains**: nested definite/indefinite CB chains (`height-percentage-003/004` family).
2. **Abspos + % height with auto-height CB** (CSS2.2 §10.5 special case for abspos containing block).
3. **Grid/flex definite height for % children** (css-sizing-3 / css-flexbox / css-grid): port minimal cases; we have px/fr-row and flex px/percent cases started.
4. **Replaced sizing** (css-images-3 / css-sizing-4 aspect-ratio): max-width/max-height/min-width percent combinations.
5. **Table cell % width/height** (CSS2.2 §17 + css-tables).

## Notes

- Local tests are the executable oracles in this repo; WPT names/families are the source mapping.
- When importing a WPT case, keep the WPT path/name in the test comment.
- Prefer reduced, deterministic cases (fixed fonts/sizes) over full-page fixtures.
