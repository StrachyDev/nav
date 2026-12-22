// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

/// An RGBA color with 8-bit channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl Color {
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    pub const WHITE: Self = Self::rgb(255, 255, 255);
    pub const RED: Self = Self::rgb(255, 0, 0);
    pub const GREEN: Self = Self::rgb(0, 128, 0);
    pub const BLUE: Self = Self::rgb(0, 0, 255);
    pub const TRANSPARENT: Self = Self {
        red: 0,
        green: 0,
        blue: 0,
        alpha: 0,
    };

    /// Creates an opaque color from red, green and blue channels.
    pub const fn rgb(red: u8, green: u8, blue: u8) -> Self {
        Self {
            red,
            green,
            blue,
            alpha: 255,
        }
    }

    /// Creates a color from an alpha value in the `0.0..=1.0` range.
    pub fn rgba(red: u8, green: u8, blue: u8, alpha: f32) -> Self {
        Self {
            red,
            green,
            blue,
            alpha: (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
        }
    }
}

/// One color stop of a linear gradient.
#[derive(Clone, Debug, PartialEq)]
pub struct GradientStop {
    /// The color at this stop.
    pub color: Color,
    /// Position along the gradient line, normalized to `0.0..=1.0`.
    pub position: f32,
}

/// Direction of a linear gradient before the box size is known.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientDirection {
    /// An explicit angle in degrees: `0` points up and angles increase
    /// clockwise, matching the CSS convention.
    Angle(f32),
    /// A corner keyword such as `to top right`, resolved against the box.
    Corner {
        /// The gradient points towards the right edge.
        right: bool,
        /// The gradient points towards the bottom edge.
        bottom: bool,
    },
}

/// A `linear-gradient()` background layer.
#[derive(Clone, Debug, PartialEq)]
pub struct LinearGradient {
    /// The direction of the gradient line.
    pub direction: GradientDirection,
    /// Color stops sorted by position, with the first at `0` and the last at
    /// `1` after normalization.
    pub stops: Vec<GradientStop>,
}

/// A `background-image` layer: a gradient or a decoded image URL.
///
/// The URL is kept exactly as written in the stylesheet; page loading
/// resolves and fetches it, keyed by that string, like `content: url()`.
#[derive(Clone, Debug, PartialEq)]
pub enum BackgroundImage {
    /// A `linear-gradient(...)` layer.
    Gradient(Box<LinearGradient>),
    /// A `url(...)` layer.
    Url(String),
}

/// How a background image is sized within its positioning area.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum BackgroundSize {
    /// The image's natural size (`auto auto`).
    #[default]
    Auto,
    /// Scale to cover the whole area, cropping the overflow.
    Cover,
    /// Scale to fit entirely inside the area, leaving empty space.
    Contain,
    /// Explicit width and height; `Dimension::Auto` keeps the aspect ratio
    /// from the other dimension (or the natural size when both are auto).
    Explicit(Dimension, Dimension),
}

/// Whether (and how) a background image tiles its positioning area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackgroundRepeat {
    /// Tile in both directions.
    #[default]
    Repeat,
    /// Paint a single copy at the background position.
    NoRepeat,
    /// Tile horizontally only.
    RepeatX,
    /// Tile vertically only.
    RepeatY,
}

/// The `background-position` of a background layer.
///
/// Each axis is a [`Dimension`]: `Percent(p)` aligns at `p`% of the free
/// space (`0%` is the start, `100%` the end — the form keywords such as
/// `left`/`center`/`right` resolve to), while pixel lengths (including
/// `calc()`) are absolute offsets from the start edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BackgroundPosition {
    pub x: Dimension,
    pub y: Dimension,
}

impl Default for BackgroundPosition {
    fn default() -> Self {
        Self {
            x: Dimension::Percent(0.0),
            y: Dimension::Percent(0.0),
        }
    }
}

/// How a replaced element's content is fitted into its content box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ObjectFit {
    /// Stretch the content to fill the box, distorting it.
    #[default]
    Fill,
    /// Scale up or down to fit inside the box, preserving the ratio
    /// (letterboxed, anchored by `object-position`).
    Contain,
    /// Scale to cover the box, preserving the ratio and cropping overflow.
    Cover,
    /// Keep the natural size, anchored by `object-position` and cropped.
    None,
    /// Like `none` when the content fits, otherwise like `contain`.
    ScaleDown,
}

/// One `box-shadow` layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    /// Blur radius; zero is a hard-edged shadow.
    pub blur: f32,
    /// Spread distance: positive grows the shadow shape, negative shrinks it.
    pub spread: f32,
    /// Shadow color; `None` resolves to the element's `color` at paint time.
    pub color: Option<Color>,
    /// Whether the shadow is cast inside the box instead of outside it.
    pub inset: bool,
}

/// How a box is positioned in the layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Position {
    #[default]
    Static,
    Relative,
    /// In flow like `relative`, but shifted to stay inside the scrollport
    /// when scrolling passes its inset offsets, until its containing block
    /// ends. The shift is applied at paint/hit-test time from the scroll
    /// position, not in the cached layout.
    Sticky,
    Absolute,
    Fixed,
}

impl Position {
    /// Returns whether boxes with this position do not participate in flow.
    pub fn is_out_of_flow(self) -> bool {
        matches!(self, Self::Absolute | Self::Fixed)
    }

    /// Returns whether the box establishes a containing block for positioned
    /// descendants.
    pub fn is_positioned(self) -> bool {
        !matches!(self, Self::Static)
    }
}

/// The outer display type of an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    /// The element and its subtree are not displayed.
    None,
    /// The element generates a block-level box.
    Block,
    /// The element generates a block-level box that establishes a BFC.
    FlowRoot,
    /// The element generates an inline-level box.
    Inline,
    /// The element does not generate a box; its children participate in the
    /// parent formatting context.
    Contents,
    /// The element generates an inline-level block container whose contents
    /// are laid out in a block formatting context.
    InlineBlock,
    /// The element generates a block-level flex container.
    Flex,
    /// The element generates a block-level grid container.
    Grid,
    /// The element generates an inline-level flex container.
    InlineFlex,
    /// The element generates an inline-level grid container.
    InlineGrid,
    /// The element generates a table box.
    Table,
    /// The element generates an inline-level table box.
    InlineTable,
    /// The element generates a table row box.
    TableRow,
    /// The element generates a row group box (`tbody` and friends).
    TableRowGroup,
    /// The element generates a header-group box; laid out like a row group.
    TableHeaderGroup,
    /// The element generates a footer-group box; laid out like a row group.
    TableFooterGroup,
    /// The element generates a table cell box.
    TableCell,
    /// The element generates a table column box (no content of its own).
    TableColumn,
    /// The element generates a column group box.
    TableColumnGroup,
    /// The element generates a block-level box with a marker.
    ListItem,
}

/// Border model for tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorderCollapse {
    Separate,
    Collapse,
}

/// One side of a `minmax()` track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrackBreadth {
    /// An absolute pixel size.
    Px(f32),
    /// A percentage of the grid container's content box.
    Percent(f32),
    /// A share of the free space in the grid container.
    Fr(f32),
    /// A content-sized track. Treated as one free-space share for columns.
    Auto,
    /// A `calc()`, `min()`, `max()` or `clamp()` length, resolved during
    /// layout against the grid container's size.
    Length(Dimension),
}

impl TrackBreadth {
    pub(crate) fn into_track_size(self) -> TrackSize {
        match self {
            Self::Px(value) => TrackSize::Px(value),
            Self::Percent(value) => TrackSize::Percent(value),
            Self::Fr(value) => TrackSize::Fr(value),
            Self::Auto => TrackSize::Auto,
            Self::Length(dimension) => TrackSize::Length(dimension),
        }
    }
}

/// The size of one explicit grid track.
#[derive(Clone, Debug, PartialEq)]
pub enum TrackSize {
    /// An absolute pixel size.
    Px(f32),
    /// A percentage of the grid container's content box.
    Percent(f32),
    /// A share of the free space in the grid container.
    Fr(f32),
    /// A content-sized track. Treated as one free-space share for columns.
    Auto,
    /// A `calc()`, `min()`, `max()` or `clamp()` length, resolved during
    /// layout against the grid container's size.
    Length(Dimension),
    /// A track with an explicit minimum and maximum.
    MinMax {
        min: TrackBreadth,
        max: TrackBreadth,
    },
    /// `repeat(auto-fill|auto-fit, ...)`, expanded during layout once the
    /// container size is known.
    Repeat {
        auto_fit: bool,
        tracks: Vec<TrackSize>,
    },
}

/// Placement of a grid item along one axis.
///
/// Line numbers are 1-based; negative values count backwards from the last
/// explicit line. `1 / -1` therefore spans the whole explicit grid. A placement
/// with neither line uses `span` for auto-placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridPlacement {
    /// Explicit start line, if any.
    pub start: Option<i32>,
    /// Explicit end line, if any.
    pub end: Option<i32>,
    /// Number of tracks to span when one side is not an explicit line.
    pub span: u16,
}

impl GridPlacement {
    /// A default auto-placement spanning one track.
    pub const AUTO: Self = Self {
        start: None,
        end: None,
        span: 1,
    };
}

impl Default for GridPlacement {
    fn default() -> Self {
        Self::AUTO
    }
}

/// The direction in which auto-placement fills a grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GridAutoFlow {
    /// Fill each row before moving to the next.
    #[default]
    Row,
    /// Row flow that backfills holes left by larger items.
    RowDense,
}

/// The main-axis direction of a flex container.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlexDirection {
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

/// Whether flex items are forced onto a single line or may wrap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlexWrap {
    #[default]
    NoWrap,
    Wrap,
    WrapReverse,
}

/// How a flex container distributes free space along its main axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JustifyContent {
    FlexStart,
    FlexEnd,
    Center,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

/// How a flex container aligns items along its cross axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignItems {
    FlexStart,
    FlexEnd,
    Center,
    Stretch,
}

/// The cross-axis alignment of a single flex item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AlignSelf {
    /// Defer to the container's `align-items`.
    #[default]
    Auto,
    FlexStart,
    FlexEnd,
    Center,
    Stretch,
}

impl AlignSelf {
    /// Resolves `auto` against the container's `align-items`.
    pub fn resolve(self, container: AlignItems) -> AlignItems {
        match self {
            Self::Auto => container,
            Self::FlexStart => AlignItems::FlexStart,
            Self::FlexEnd => AlignItems::FlexEnd,
            Self::Center => AlignItems::Center,
            Self::Stretch => AlignItems::Stretch,
        }
    }
}

/// The weight of a font.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontWeight {
    #[default]
    Normal,
    Bold,
}

/// The slant of a font.
///
/// CSS distinguishes `italic` from `oblique`; Nav renders both with the bundled
/// oblique face, so they share one computed value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontStyle {
    #[default]
    Normal,
    Italic,
}

/// The computed line height of a box.
///
/// Unitless factors stay unitless so they keep scaling with the font size of
/// descendants. Lengths are absolute pixels once computed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum LineHeight {
    /// The user agent's normal line height, currently `font_size * 1.2`.
    #[default]
    Normal,
    /// A multiple of the element's own font size.
    Number(f32),
    /// An absolute length in pixels.
    Px(f32),
}

impl LineHeight {
    /// Returns the used line height for `font_size`.
    pub fn used(self, font_size: f32) -> f32 {
        match self {
            Self::Normal => font_size * 1.2,
            Self::Number(factor) => font_size * factor,
            Self::Px(value) => value,
        }
    }
}

/// A font size as specified, before relative units are resolved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FontSizeSpec {
    Px(f32),
    Em(f32),
    Rem(f32),
    Percent(f32),
}

impl FontSizeSpec {
    /// Resolves the size against the parent and root font sizes.
    ///
    /// `em` and percentages refer to the parent's computed size, while `rem`
    /// refers to the root element's computed size (or the initial size when
    /// the declaration is on the root element itself).
    pub(super) fn resolve(self, parent_font_size: f32, root_font_size: f32) -> f32 {
        let value = match self {
            Self::Px(value) => value,
            Self::Em(value) => parent_font_size * value,
            Self::Rem(value) => root_font_size * value,
            Self::Percent(percent) => parent_font_size * percent / 100.0,
        };
        value.max(0.0)
    }
}

/// A line height as specified, before relative lengths are resolved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum LineHeightSpec {
    Normal,
    Number(f32),
    Px(f32),
    Em(f32),
    Rem(f32),
    Percent(f32),
}

impl LineHeightSpec {
    /// Resolves the line height against the element's own font size.
    ///
    /// `rem` uses the root font size. Lengths and percentages become absolute
    /// computed lengths so descendants inherit a fixed value, while unitless
    /// numbers remain factors.
    pub(crate) fn resolve(self, font_size: f32, root_font_size: f32) -> LineHeight {
        match self {
            Self::Normal => LineHeight::Normal,
            Self::Number(value) => LineHeight::Number(value),
            Self::Px(value) => LineHeight::Px(value),
            Self::Em(value) => LineHeight::Px(font_size * value),
            Self::Rem(value) => LineHeight::Px(root_font_size * value),
            Self::Percent(percent) => LineHeight::Px(font_size * percent / 100.0),
        }
    }
}

/// A letter spacing as specified, before relative lengths are resolved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum LetterSpacingSpec {
    Px(f32),
    Em(f32),
    Rem(f32),
}

impl LetterSpacingSpec {
    /// Resolves the spacing to a fixed pixel value.
    ///
    /// `em` refers to the element's own font size and `rem` to the root font
    /// size. The computed value is inherited as an absolute length.
    pub(crate) fn resolve(self, font_size: f32, root_font_size: f32) -> f32 {
        match self {
            Self::Px(value) => value,
            Self::Em(value) => font_size * value,
            Self::Rem(value) => root_font_size * value,
        }
    }
}

/// Case transformation applied to text at layout time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextTransform {
    #[default]
    None,
    Uppercase,
    Lowercase,
    Capitalize,
}

/// Decoration lines painted across a text run.
///
/// The value is a set because CSS allows combining `underline`, `overline` and
/// `line-through` in one declaration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextDecoration {
    pub underline: bool,
    pub overline: bool,
    pub line_through: bool,
}

impl TextDecoration {
    pub const NONE: Self = Self {
        underline: false,
        overline: false,
        line_through: false,
    };

    /// Returns `true` when at least one line must be painted.
    pub fn any(self) -> bool {
        self.underline || self.overline || self.line_through
    }
}

/// The border line style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BorderStyle {
    #[default]
    None,
    Solid,
    Dashed,
    Dotted,
}

/// A physical side of a box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

/// The line style of each border side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BorderStyles {
    pub top: BorderStyle,
    pub right: BorderStyle,
    pub bottom: BorderStyle,
    pub left: BorderStyle,
}

impl BorderStyles {
    pub const NONE: Self = Self {
        top: BorderStyle::None,
        right: BorderStyle::None,
        bottom: BorderStyle::None,
        left: BorderStyle::None,
    };

    pub const fn all(style: BorderStyle) -> Self {
        Self {
            top: style,
            right: style,
            bottom: style,
            left: style,
        }
    }
}

/// The color of each border side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BorderColors {
    pub top: Color,
    pub right: Color,
    pub bottom: Color,
    pub left: Color,
}

impl BorderColors {
    pub const BLACK: Self = Self::all(Color::BLACK);

    pub const fn all(color: Color) -> Self {
        Self {
            top: color,
            right: color,
            bottom: color,
            left: color,
        }
    }
}

/// How content overflowing a box is handled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Overflow {
    #[default]
    Visible,
    /// Clip the content without exposing a scroll container to the viewer.
    Hidden,
    /// Clip the content and expose a scroll container when it overflows.
    Auto,
    /// Clip the content and always expose a scroll container.
    Scroll,
}

/// Whether an element paints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Visibility {
    #[default]
    Visible,
    Hidden,
}

/// Whether an element can be the target of pointer hit-testing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointerEvents {
    #[default]
    Auto,
    None,
}

/// Axis and strictness for scroll snap containers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollSnapType {
    #[default]
    None,
    XMandatory,
    XProximity,
    YMandatory,
    YProximity,
}

/// Alignment requested by a child in a scroll snap container.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollSnapAlign {
    #[default]
    None,
    Start,
    Center,
    End,
}

/// Side on which a block floats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FloatSide {
    #[default]
    None,
    Left,
    Right,
}

/// Sides a block must clear before it is placed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Clear {
    #[default]
    None,
    Left,
    Right,
    Both,
}

/// Horizontal alignment of inline content inside a block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Whether inline content may wrap at line boundaries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WhiteSpace {
    #[default]
    Normal,
    Nowrap,
    Pre,
    PreWrap,
    PreLine,
}

/// How unbreakable words may be split to prevent overflow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverflowWrap {
    #[default]
    Normal,
    /// Break at word boundaries when possible, but also inside a word when it
    /// would otherwise overflow its line box.
    Anywhere,
    /// Legacy alias for `anywhere` (emergency wrapping).
    BreakWord,
    /// Break between any characters (from `word-break: break-all`).
    BreakAll,
}

/// Whether `width` refers to the content box or the border box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoxSizing {
    #[default]
    ContentBox,
    BorderBox,
}

/// Vertical alignment of an inline-level box within its line.
///
/// Lengths are translations: a positive value raises the box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum VerticalAlign {
    #[default]
    Baseline,
    Middle,
    Top,
    Bottom,
    Sub,
    Super,
    Length(f32),
}

/// Four physical edges, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edges {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

/// Corner radii for the four corners, in CSS order.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BorderRadius {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_right: f32,
    pub bottom_left: f32,
}

impl Edges {
    pub const ZERO: Self = Self {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };

    /// Creates edges with the same value on every side.
    pub const fn all(value: f32) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }
}

/// The four paddings of a box, before percentages are resolved.
///
/// Unlike margins, padding percentages always resolve against the containing
/// block's *width*, even on the vertical axis. This is what makes the
/// `height: 0; padding-top: 150%` aspect-ratio trick work.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Padding {
    pub top: Dimension,
    pub right: Dimension,
    pub bottom: Dimension,
    pub left: Dimension,
}

impl Padding {
    pub const ZERO: Self = Self {
        top: Dimension::Px(0.0),
        right: Dimension::Px(0.0),
        bottom: Dimension::Px(0.0),
        left: Dimension::Px(0.0),
    };

    /// Resolves every side against the containing block width.
    pub fn resolve(self, containing_width: f32) -> Edges {
        Edges {
            top: self.top.resolve(containing_width).unwrap_or(0.0),
            right: self.right.resolve(containing_width).unwrap_or(0.0),
            bottom: self.bottom.resolve(containing_width).unwrap_or(0.0),
            left: self.left.resolve(containing_width).unwrap_or(0.0),
        }
    }

    /// Returns whether any side depends on the containing block width.
    pub fn percentage_dependent(self) -> bool {
        self.top.percentage_dependent()
            || self.right.percentage_dependent()
            || self.bottom.percentage_dependent()
            || self.left.percentage_dependent()
    }
}

/// One margin side: an absolute pixel length, a percentage, or auto.
///
/// Automatic margins are resolved by layout against the containing block. On
/// the inline axis they absorb the free space left by a definite width; on the
/// block axis they resolve to zero in normal flow. Percentage margins resolve
/// against the containing block width on every axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarginValue {
    Auto,
    Px(f32),
    Percent(f32),
}

impl MarginValue {
    const ZERO: Self = Self::Px(0.0);

    /// Returns the pixel value, treating `auto` as zero.
    ///
    /// This does not resolve percentages; use `resolve` when the containing
    /// block width is known.
    pub fn px(self) -> f32 {
        match self {
            Self::Auto => 0.0,
            Self::Px(value) => value,
            Self::Percent(_) => 0.0,
        }
    }

    /// Resolves the margin against the containing block width.
    pub fn resolve(self, containing_width: f32) -> f32 {
        match self {
            Self::Auto => 0.0,
            Self::Px(value) => value,
            Self::Percent(percent) => containing_width * percent / 100.0,
        }
    }

    /// Returns whether this margin is automatic.
    pub fn is_auto(self) -> bool {
        matches!(self, Self::Auto)
    }
}

impl Default for MarginValue {
    fn default() -> Self {
        Self::ZERO
    }
}

/// The four margins of a box, before automatic margins are resolved.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Margins {
    pub top: MarginValue,
    pub right: MarginValue,
    pub bottom: MarginValue,
    pub left: MarginValue,
}

impl Margins {
    pub const ZERO: Self = Self {
        top: MarginValue::ZERO,
        right: MarginValue::ZERO,
        bottom: MarginValue::ZERO,
        left: MarginValue::ZERO,
    };

    /// Returns the pixel margins, resolving `auto` to zero.
    pub fn px(self) -> Edges {
        Edges {
            top: self.top.px(),
            right: self.right.px(),
            bottom: self.bottom.px(),
            left: self.left.px(),
        }
    }

    /// Resolves margins against the containing block width.
    pub fn resolve(self, containing_width: f32) -> Edges {
        Edges {
            top: self.top.resolve(containing_width),
            right: self.right.resolve(containing_width),
            bottom: self.bottom.resolve(containing_width),
            left: self.left.resolve(containing_width),
        }
    }
}

/// A length expressed as a linear combination of pixels and a percentage.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CalcLength {
    pub px: f32,
    pub percent: f32,
}

impl CalcLength {
    /// Resolves the percentage part against `reference`.
    pub fn resolve(self, reference: f32) -> f32 {
        self.px + reference * self.percent / 100.0
    }
}

/// A CSS math function that combines lengths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MathOp {
    Min,
    Max,
    Clamp,
}

/// A dimension that can be automatic, an absolute pixel length, or a
/// percentage of the containing block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dimension {
    Auto,
    /// Intrinsic minimum content size.
    MinContent,
    /// Intrinsic maximum content size.
    MaxContent,
    Px(f32),
    Percent(f32),
    /// A `calc()` result combining absolute pixels and a percentage.
    Calc(CalcLength),
    /// A `min()`, `max()` or `clamp()` result whose arguments mix units.
    Math {
        op: MathOp,
        args: [CalcLength; 4],
        count: u8,
    },
}

/// A maximum height, optionally relative to the viewport height.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum MaxHeight {
    #[default]
    None,
    Px(f32),
    Vh(f32),
}

/// A minimum height, optionally relative to the viewport height.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum MinHeight {
    #[default]
    Auto,
    Px(f32),
    Vh(f32),
}

impl Dimension {
    /// Resolves the dimension against a reference length, if it is definite.
    ///
    /// `Percent` values are stored as percentages (`50.0` means `50%`).
    pub fn resolve(self, reference: f32) -> Option<f32> {
        match self {
            Self::Px(value) => Some(value),
            Self::Percent(percent) => Some(reference * percent / 100.0),
            Self::Calc(value) => Some(value.resolve(reference)),
            Self::Math { op, args, count } => {
                let args = &args[..count as usize];
                let mut values = [0.0; 4];
                for (slot, arg) in values.iter_mut().zip(args) {
                    *slot = arg.resolve(reference);
                }
                Some(apply_math(op, &values[..args.len()]))
            }
            Self::Auto | Self::MinContent | Self::MaxContent => None,
        }
    }

    /// Returns whether resolving this dimension depends on the reference size.
    pub fn percentage_dependent(self) -> bool {
        match self {
            Self::Percent(percent) => percent.abs() > f32::EPSILON,
            Self::Calc(value) => value.percent.abs() > f32::EPSILON,
            Self::Math { args, count, .. } => args[..count as usize]
                .iter()
                .any(|value| value.percent.abs() > f32::EPSILON),
            Self::Auto | Self::MinContent | Self::MaxContent | Self::Px(_) => false,
        }
    }

    /// Resolves a dimension that does not depend on the reference size.
    pub fn absolute_px(self) -> Option<f32> {
        if self.percentage_dependent() {
            return None;
        }
        self.resolve(0.0)
    }
}

/// Applies `min`, `max` or `clamp` to resolved values.
pub(crate) fn apply_math(op: MathOp, values: &[f32]) -> f32 {
    match op {
        MathOp::Min => values.iter().copied().fold(f32::INFINITY, f32::min),
        MathOp::Max => values.iter().copied().fold(f32::NEG_INFINITY, f32::max),
        MathOp::Clamp => values[1].min(values[2]).max(values[0]),
    }
}

/// Custom properties inherited from an element's ancestors.
///
/// Values are stored in scoped deltas rather than copied into a flat map for
/// every element. Large pages often set dozens of custom properties on the
/// universal selector; copying the accumulated map per element would multiply
/// memory use by the number of nodes. A local override pushes a new layer whose
/// parent is the inherited table, so overriding one variable stays cheap even
/// when the parent defines thousands of them.
#[derive(Clone, Debug, Default)]
pub(crate) struct CustomProperties {
    // Local overrides are usually tiny. They come first so equality can reject
    // differing maps before walking the inherited chain.
    own: HashMap<Arc<str>, Arc<str>>,
    parent: Option<Arc<Self>>,
    /// Order-independent hash of the own entries and the parent hash.
    ///
    /// It gives style interning a constant-time discriminator instead of
    /// comparing potentially thousands of inherited variables per element.
    hash: u64,
}

impl PartialEq for CustomProperties {
    fn eq(&self, other: &Self) -> bool {
        self.hash == other.hash && self.own == other.own && self.parent == other.parent
    }
}

impl CustomProperties {
    pub(super) fn get(&self, name: &str) -> Option<&str> {
        self.own
            .get(name)
            .map(Arc::as_ref)
            .or_else(|| self.parent.as_deref().and_then(|parent| parent.get(name)))
    }

    pub(super) fn insert(&mut self, name: Arc<str>, value: Arc<str>) {
        if let Some(old) = self.own.get(&name) {
            self.hash ^= hash_entry(&name, old);
        }
        self.hash ^= hash_entry(&name, &value);
        self.own.insert(name, value);
    }
}

pub(super) fn hash_entry(name: &str, value: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    name.hash(&mut hasher);
    value.hash(&mut hasher);
    hasher.finish()
}

/// A shared, interned custom-property table.
///
/// The pointer fast path matters for style deduplication: sibling elements that
/// inherit the same table compare in constant time instead of re-walking every
/// variable.
#[derive(Clone, Debug, Default)]
pub(crate) struct CustomPropertySet(Arc<CustomProperties>);

impl PartialEq for CustomPropertySet {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}

impl CustomPropertySet {
    pub(super) fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name)
    }

    pub(super) fn get_mut(&mut self) -> Option<&mut CustomProperties> {
        Arc::get_mut(&mut self.0)
    }

    /// Pushes a one-entry layer over the current table.
    pub(super) fn layer(&self, name: Arc<str>, value: Arc<str>) -> Self {
        let hash = self.0.hash ^ hash_entry(&name, &value);
        Self(Arc::new(CustomProperties {
            own: HashMap::from([(name, value)]),
            parent: Some(Arc::clone(&self.0)),
            hash,
        }))
    }

    /// Returns the table's cached content hash.
    pub(crate) fn fingerprint(&self) -> u64 {
        self.0.hash
    }
}

impl std::ops::Deref for CustomPropertySet {
    type Target = CustomProperties;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// A parsed `content` value for a generated pseudo-element.
///
/// Atoms are resolved when styles are computed: `attr()` needs the originating
/// element and counters need the element's position in document order.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// `none`, `normal`, or an empty value: no generated box.
    None,
    /// One or more values concatenated into the generated box.
    Atoms(Vec<ContentAtom>),
}

/// One component of a `content` value.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentAtom {
    /// A quoted literal string.
    Text(String),
    /// `attr(name)`: the value of an attribute of the originating element.
    Attr(String),
    /// `counter(name)` or `counter(name, style)`.
    Counter { name: String, style: CounterStyle },
    /// `counters(name, separator)` with an optional counter style.
    Counters {
        name: String,
        separator: String,
        style: CounterStyle,
    },
    /// `url(...)`: an image generated by the pseudo-element.
    Image(String),
}

/// Numbering system used by `counter()` and `counters()`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CounterStyle {
    #[default]
    Decimal,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
    /// `none`: the counter contributes no text.
    None,
}

/// One `<ident> [<integer>]` pair of `counter-reset`/`counter-increment`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CounterChange {
    pub(crate) name: String,
    pub(crate) value: i32,
}

/// Generic font family selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GenericFontFamily {
    #[default]
    SansSerif,
    Serif,
    Monospace,
}

/// Font family selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontFamily {
    Generic(GenericFontFamily),
    /// A named family from `font-family` (e.g. "Arial", "Noto Sans Mono").
    Named(Box<str>),
    /// A CSS font-family list: named candidates tried in order, then a generic
    /// family used when none of the named families is available.
    Stack(Box<[Box<str>]>, GenericFontFamily),
}

impl Default for FontFamily {
    fn default() -> Self {
        Self::Generic(GenericFontFamily::SansSerif)
    }
}

impl FontFamily {
    pub fn generic(&self) -> GenericFontFamily {
        match self {
            Self::Generic(g) | Self::Stack(_, g) => *g,
            Self::Named(name) => generic_family_for_name(name),
        }
    }

    /// The named families to try, in source order.
    pub fn named_families(&self) -> &[Box<str>] {
        match self {
            Self::Named(name) => std::slice::from_ref(name),
            Self::Stack(names, _) => names,
            Self::Generic(_) => &[],
        }
    }
}

/// The bundled generic family a bare family name maps to.
pub(crate) fn generic_family_for_name(name: &str) -> GenericFontFamily {
    as_generic_family(name).unwrap_or(GenericFontFamily::SansSerif)
}

/// Returns the generic family denoted by `name`, if it is a generic-family
/// keyword or a well-known local name for one of the bundled fonts.
pub(crate) fn as_generic_family(name: &str) -> Option<GenericFontFamily> {
    match name.trim().to_ascii_lowercase().as_str() {
        "sans-serif" | "system-ui" | "ui-sans-serif" | "arial" | "helvetica" => {
            Some(GenericFontFamily::SansSerif)
        }
        "serif" | "times" | "times new roman" | "georgia" | "palatino" => {
            Some(GenericFontFamily::Serif)
        }
        "monospace" | "ui-monospace" | "courier" | "courier new" | "consolas" | "menlo"
        | "monaco" | "liberation mono" | "dejavu sans mono" | "noto sans mono" => {
            Some(GenericFontFamily::Monospace)
        }
        _ => None,
    }
}
