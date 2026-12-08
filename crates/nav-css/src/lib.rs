// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Minimal CSS engine for the Nav browser engine.
//!
//! The current subset supports type, universal, id, class, attribute and
//! descendant selectors plus the child and sibling combinators, `@media`
//! blocks filtered by media type and viewport width, the cascade, inline
//! `style` attributes, `!important`,
//! and the properties needed by the first block layout: `display` (including
//! `flex`), `color`, `background-color`, `font-size`, `font-weight`,
//! `line-height`, `width`, `height`, `min-width`, `max-width`, `margin`,
//! `padding`, simple solid `border`s, `overflow`, `text-align`, `box-sizing`,
//! `white-space`, `vertical-align`, and the flex container properties
//! `flex-direction`, `justify-content` and `align-items`. Lengths are expressed
//! in pixels, with percentages supported for `width`, `min-width` and
//! `max-width`; relative units are supported for `font-size` and `line-height`.

mod selector;
mod style;
mod stylesheet;
mod tree;

pub use style::{
    AlignItems, BorderStyle, BoxSizing, Color, ComputedStyle, Dimension, Display, Edges,
    FlexDirection, FontWeight, JustifyContent, LineHeight, MarginValue, Margins, Overflow,
    TextAlign, VerticalAlign, WhiteSpace,
};
pub use stylesheet::{
    StyleSheet, StyleSource, style_sources_from_document, stylesheets_from_document,
};
pub use tree::{DEFAULT_VIEWPORT_WIDTH, StyleTree};
