# TDD matrix (spec-driven)

Rule: **spec rule -> reduced case -> failing/verified test -> fix -> keep test**.

Status: `todo` | `red` | `green` | `n/a`

## Paint (CSS 2.1 Appendix E / stacking)

| Status | Case | Test |
|---|---|---|
| green | In-flow block border/bg paints before float bg | `nav-paint/tests/paint.rs::in_flow_block_border_paints_before_float_background` |
| green | Float paints before inline text in following in-flow block | `nav-paint/tests/paint.rs::float_paints_before_inline_text_in_following_block` |
| green | Nested container float/block ordering | `nav-paint/tests/paint.rs::float_inside_nested_container_paints_over_sibling_block_border` |
| green | Non-BFC block border paints behind float; float may be nested in sibling block (Wikipedia structure) | `nav-paint/tests/paint.rs::in_flow_block_border_paints_behind_float`, `nav-paint/tests/paint.rs::nested_in_flow_block_border_paints_behind_float`, `nav-paint/tests/paint.rs::border_paints_behind_float_nested_in_sibling_block` |
| todo | Inline text inside block paints over overlapping float (same block) |  |
| todo | Positioned descendants paint above normal flow (z-index/auto) |  |
| todo | Stacking context isolation (opacity/transform/z-index) |  |

## Replaced sizing (CSS sizing/images + HTML presentational hints)

| Status | Case | Test |
|---|---|---|
| green | HTML width/height attributes map as presentational hints | `nav-css/tests/cascade.rs::html_width_height_attributes_are_presentational_hints` |
| green | Author CSS overrides presentational width/height | `nav-css/tests/cascade.rs::author_css_overrides_presentational_width_height_attributes` |
| green | Width+height attributes produce used size | `nav-layout/tests/layout.rs::replaced_image_uses_html_dimension_attributes_and_respects_containing_width` |
| green | max-width:100% constrains intrinsic image in layout | `nav-layout/tests/layout.rs::replaced_image_max_width_percent_constrains_preferred_width` |
| green | Width attribute only preserves aspect ratio | `nav-layout/tests/layout.rs::replaced_image_width_attribute_preserves_aspect_ratio_when_height_auto` |
| green | Height attribute only preserves aspect ratio | `nav-layout/tests/layout.rs::replaced_image_height_attribute_preserves_aspect_ratio_when_width_auto` |
| green | Percent width attribute resolves against containing block | `nav-layout/tests/layout.rs::replaced_image_percent_width_attribute_resolves_against_containing_block` |
| green | Percent max-width on replaced element resolves against containing block (float context) | `nav-layout/tests/layout.rs::percent_max_width_on_replaced_element_resolves_against_containing_block` |
| green | Replaced flex item: definite flex main size + max-height clamps height without shrinking definite width (Firefox oracle) | `nav-layout/tests/layout.rs::replaced_flex_item_respects_max_height_when_main_size_is_forced` |
| green | Replaced grid item: auto width + max-height (Firefox oracle) | `nav-layout/tests/layout.rs::replaced_grid_item_auto_width_respects_max_height` |
| green | Replaced grid item: definite % width keeps width when max-height clamps (Firefox oracle) | `nav-layout/tests/layout.rs::replaced_grid_item_percent_width_keeps_definite_width_when_max_height_clamps` |
| green | Replaced grid min-content track uses intrinsic image size (Firefox oracle) | `nav-layout/tests/layout.rs::replaced_grid_min_content_column_uses_intrinsic_image_size` |
| green | Grid spanning item over min-content + 1fr rows does not inflate min-content row (CSS Grid row sizing) | `nav-layout/tests/layout.rs::grid_spanning_item_does_not_inflate_min_content_sibling_rows` |
| green | Replaced absolute auto width respects max-height (Firefox oracle) | `nav-layout/tests/layout.rs::replaced_absolute_auto_width_respects_max_height` |
| green | Replaced absolute definite width keeps width when max-height clamps (Firefox oracle) | `nav-layout/tests/layout.rs::replaced_absolute_width_definite_keeps_width_when_max_height_clamps` |
| green | Replaced min-width overrides max-width (Firefox oracle) | `nav-layout/tests/layout.rs::replaced_min_width_overrides_max_width` |
| green | Replaced % height is auto when containing-block height is indefinite (Firefox oracle) | `nav-layout/tests/layout.rs::replaced_percent_height_is_auto_when_containing_block_height_is_indefinite` |
| green | Replaced max-width and max-height both constrain by ratio (Firefox oracle) | `nav-layout/tests/layout.rs::replaced_max_width_and_max_height_both_constrain_by_ratio` |
| green | Replaced abspos auto size does not stretch to opposite horizontal insets (Firefox oracle) | `nav-layout/tests/layout.rs::replaced_absolute_auto_size_does_not_stretch_to_opposite_insets_horizontal` |
| green | Replaced abspos auto size does not stretch to opposite vertical insets (Firefox oracle) | `nav-layout/tests/layout.rs::replaced_absolute_auto_size_does_not_stretch_to_opposite_insets_vertical` |
| green | Percent padding resolves against containing-block width (Firefox oracle) | `nav-layout/tests/layout.rs::percent_padding_resolves_against_containing_block_width` |
| green | Auto-width block fills containing-block content width (Firefox oracle) | `nav-layout/tests/layout.rs::auto_width_block_fills_containing_block_content_width` |
| green | % height treated as auto when containing-block height is indefinite (Firefox oracle) | `nav-layout/tests/layout.rs::percent_height_treated_as_auto_when_containing_block_height_indefinite` |
| green | Margin % resolves against containing-block width (Firefox oracle) | `nav-layout/tests/layout.rs::percent_margin_resolves_against_containing_block_width` |
| green | Replaced % height resolves against definite containing-block height | `nav-layout/tests/layout.rs::replaced_percent_height_resolves_against_definite_containing_block_height` |
| green | % height resolves against definite containing-block height (normal block) | `nav-layout/tests/layout.rs::percent_height_resolves_against_definite_containing_block_height` |
| green | Root % height resolves against viewport (initial containing block) | `nav-layout/tests/layout.rs::root_percent_height_resolves_against_viewport_height` |
| green | Abspos % width/height/top/left resolve against positioned ancestor padding box | `nav-layout/tests/layout.rs::absolute_percent_box_resolves_against_positioned_padding_box` |
| green | Abspos % bottom/right resolve against positioned ancestor padding box (Firefox oracle: x/y/w/h=328/178/50/20 relative to padding box) | `nav-layout/tests/layout.rs::absolute_percent_bottom_resolves_against_positioned_padding_box` |

## Layout / formatting contexts

| Status | Case | Test |
|---|---|---|
| green | Float reduces line box width (text wraps) | `nav-layout/tests/layout.rs::float_reduces_line_box_width_for_inline_content` |
| green | Clear moves below float | `nav-layout/tests/layout.rs::clear_left_moves_box_below_float` |
| green | BFC contains float (overflow:hidden/auto) | `nav-layout/tests/layout.rs::overflow_hidden_establishes_bfc_containing_floats`, `overflow_auto_establishes_bfc_containing_floats` |
| green | Non-BFC block does not contain float | `nav-layout/tests/layout.rs::non_bfc_block_does_not_contain_float` |
| green | BFC contains float below padding | `nav-layout/tests/layout.rs::bfc_contains_float_below_padding` |
| green | clear:both moves below tallest float | `nav-layout/tests/layout.rs::clear_both_moves_below_tallest_float` |
| green | BFC height includes tallest float/in-flow content | `nav-layout/tests/layout.rs::bfc_height_includes_tallest_of_float_and_in_flow_content` |
| green | BFC block avoids float overlap (border box must not overlap float margin box) | `nav-layout/tests/layout.rs::bfc_block_avoids_left_float`, `nav-layout/tests/layout.rs::bfc_heading_block_avoids_right_float_like_wikipedia` |
| green | display:flow-root establishes BFC and avoids floats | `nav-layout/tests/layout.rs::flow_root_block_avoids_float` |
| green | display:flow-root establishes BFC and prevents margin collapse with children | `nav-layout/tests/layout.rs::flow_root_prevents_margin_collapse_with_children` |
| green | Block beside float keeps full width (line boxes shrink) | `nav-layout/tests/layout.rs::in_flow_block_starts_beside_float_while_lines_wrap` |
| green | Inline text wraps below float after float height | `nav-layout/tests/layout.rs::inline_text_wraps_below_float_when_float_ends` |
| green | BR forces line break | `nav-layout/tests/layout.rs::br_forces_line_break` |
| green | white-space:nowrap keeps text on one line | `nav-layout/tests/layout.rs::white_space_nowrap_keeps_text_on_one_line` |
| green | Margin collapsing basic block siblings | `nav-layout/tests/layout.rs::vertical_margins_collapse_between_sibling_blocks` |
| green | First-child top margin collapses with parent | `nav-layout/tests/layout.rs::first_child_margin_collapses_with_parent_top` |
| green | First-child margin blocked by parent padding | `nav-layout/tests/layout.rs::first_child_margin_does_not_collapse_when_parent_has_padding` |
| green | Last-child bottom margin collapses with parent | `nav-layout/tests/layout.rs::last_child_margin_collapses_with_parent_bottom` |
| green | Negative margin collapse (sum) | `nav-layout/tests/layout.rs::negative_margins_collapse_by_sum` |
| green | Margins collapse through empty block | `nav-layout/tests/layout.rs::margins_collapse_through_empty_block` |
| todo | Table auto-layout cell width with replaced content |  |

## Resources

| Status | Case | Test |
|---|---|---|
| green | Used-CSS-image filtering reduces requests (manual probe) | `nav-engine` page load path (no automated net test) |
| todo | Protocol-relative URL resolution |  |
| todo | Retry only transient statuses (429/503) |  |

## Table layout (step 5)

| Status | Case | Test / note |
|---|---|---|
| green | Basic table layout sizing/positioning | existing layout tests |
| green | Percent width on table cell resolves against table width | `nav-layout/tests/layout.rs::table_cell_percent_width_is_respected` |
| green | border-collapse property parses/applies | `nav-css/tests/cascade.rs::border_collapse_property_parses` |
| todo | border-collapse layout/paint behavior | not implemented |
| todo | border-spacing | not implemented |
| todo | Anonymous table box generation | needs reduced cases |
| todo | Table cell baseline vertical-align | not implemented |

## Workflow

- Add a row before/when starting a case.
- Keep tests small and spec-named.
- Prefer assertions on layout/display-list values over full-page goldens.
