// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Minimal CSS engine for the Nav browser engine.
//!
//! The current subset supports type, universal, id, class, attribute and
//! descendant selectors plus the child and sibling combinators, `@media`
//! blocks filtered by media type and viewport width, the cascade, inline
//! `style` attributes, `!important`,
//! and the properties needed by the block and flex layout: `display`
//! (including `flex`), `position` with `top`/`right`/`bottom`/`left`, `color`,
//! `background-color`, `font-size`, `font-weight`, `line-height`, `width`,
//! `height`, `min-width`, `max-width`, `margin`, `padding`, simple solid
//! `border`s, `overflow`, `text-align`, `box-sizing`, `white-space`,
//! `vertical-align`, and the flex properties `flex-direction`, `flex-wrap`,
//! `justify-content`, `align-items`, `align-self`, `flex-grow`, `flex-shrink`,
//! `flex-basis`, the `flex` shorthand, `gap`, its `row-gap`/`column-gap`
//! longhands, and `order`.
//! Lengths are expressed in pixels, with percentages supported for `width`,
//! `min-width` and `max-width`; `calc()`, `min()`, `max()` and `clamp()`
//! combine pixel, percentage and `rem` values, and relative units are
//! supported for `font-size` and `line-height`.

mod selector;
mod style;
mod stylesheet;
mod tree;

pub use style::{
    AlignItems, AlignSelf, BorderRadius, BorderStyle, BoxSizing, CalcLength, Color, ComputedStyle,
    Dimension, Display, Edges, FlexDirection, FlexWrap, FontWeight, JustifyContent, LineHeight,
    MarginValue, Margins, MathOp, MaxHeight, Overflow, Position, TextAlign, VerticalAlign,
    WhiteSpace,
};
pub use stylesheet::{
    StyleSheet, StyleSource, style_sources_from_document, stylesheets_from_document,
};
pub use tree::{DEFAULT_VIEWPORT_WIDTH, StyleTree};
