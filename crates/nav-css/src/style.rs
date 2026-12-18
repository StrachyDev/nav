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
    fn resolve(self, parent_font_size: f32, root_font_size: f32) -> f32 {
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

/// One margin side: an absolute pixel length or an automatic margin.
///
/// Automatic margins are resolved by layout against the containing block. On
/// the inline axis they absorb the free space left by a definite width; on the
/// block axis they resolve to zero in normal flow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarginValue {
    Auto,
    Px(f32),
}

impl MarginValue {
    const ZERO: Self = Self::Px(0.0);

    /// Returns the pixel value, treating `auto` as zero.
    pub fn px(self) -> f32 {
        match self {
            Self::Auto => 0.0,
            Self::Px(value) => value,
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
    fn get(&self, name: &str) -> Option<&str> {
        self.own
            .get(name)
            .map(Arc::as_ref)
            .or_else(|| self.parent.as_deref().and_then(|parent| parent.get(name)))
    }

    fn insert(&mut self, name: Arc<str>, value: Arc<str>) {
        if let Some(old) = self.own.get(&name) {
            self.hash ^= hash_entry(&name, old);
        }
        self.hash ^= hash_entry(&name, &value);
        self.own.insert(name, value);
    }
}

fn hash_entry(name: &str, value: &str) -> u64 {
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
    fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name)
    }

    fn get_mut(&mut self) -> Option<&mut CustomProperties> {
        Arc::get_mut(&mut self.0)
    }

    /// Pushes a one-entry layer over the current table.
    fn layer(&self, name: Arc<str>, value: Arc<str>) -> Self {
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

/// The style values needed by the first layout implementation.
#[derive(Clone, Debug, PartialEq)]
pub struct ComputedStyle {
    pub display: Display,
    pub position: Position,
    pub float: FloatSide,
    pub clear: Clear,
    pub top: Dimension,
    pub right: Dimension,
    pub bottom: Dimension,
    pub left: Dimension,
    pub color: Color,
    pub background_color: Color,
    /// A background image layer (gradient or URL) painted over the color.
    pub background_image: Option<BackgroundImage>,
    /// How the background image is sized; ignored for gradients.
    pub background_size: BackgroundSize,
    /// Where the background image is anchored; ignored for gradients.
    pub background_position: BackgroundPosition,
    /// Whether the background image tiles; ignored for gradients.
    pub background_repeat: BackgroundRepeat,
    /// A mask image layer (URL) that modulates the box alpha.
    pub mask_image: Option<BackgroundImage>,
    /// How the mask image is sized.
    pub mask_size: BackgroundSize,
    /// Where the mask image is anchored.
    pub mask_position: BackgroundPosition,
    /// Whether the mask image tiles.
    pub mask_repeat: BackgroundRepeat,
    pub font_size: f32,
    pub font_weight: FontWeight,
    pub font_style: FontStyle,
    pub font_family: FontFamily,
    pub line_height: LineHeight,
    /// Maximum number of lines painted by `-webkit-line-clamp`. Only applies
    /// to block containers whose children are inline.
    pub line_clamp: Option<u32>,
    pub letter_spacing: f32,
    pub word_spacing: f32,
    pub text_transform: TextTransform,
    pub text_decoration: TextDecoration,
    pub width: Dimension,
    pub height: Dimension,
    pub min_width: Dimension,
    pub max_width: Dimension,
    pub max_height: MaxHeight,
    pub min_height: MinHeight,
    pub margin: Margins,
    /// Padding, resolved against the containing block width at layout time.
    pub padding: Padding,
    pub border_width: Edges,
    pub border_style: BorderStyles,
    pub border_color: BorderColors,
    pub border_radius: BorderRadius,
    pub outline_width: f32,
    pub outline_style: BorderStyle,
    pub outline_color: Color,
    pub outline_offset: f32,
    pub overflow: Overflow,
    pub overflow_x: Overflow,
    pub overflow_y: Overflow,
    pub opacity: f32,
    pub visibility: Visibility,
    pub pointer_events: PointerEvents,
    /// The `z-index` value; `None` is `auto`. Only positioned boxes (and
    /// flex/grid items) participate in stacking order with a value set.
    pub z_index: Option<i32>,
    /// How a replaced element's content fills its content box.
    pub object_fit: ObjectFit,
    /// Where fitted replaced content is anchored (default `50% 50%`).
    pub object_position: BackgroundPosition,
    /// The preferred `aspect-ratio` as `(width, height)`; `None` is `auto`
    /// (the natural ratio for replaced elements).
    pub aspect_ratio: Option<(f32, f32)>,
    /// The `box-shadow` layers, first listed on top.
    pub box_shadow: Vec<BoxShadow>,
    pub scroll_snap_type: ScrollSnapType,
    pub scroll_snap_align: ScrollSnapAlign,
    pub text_align: TextAlign,
    pub text_indent: Dimension,
    pub box_sizing: BoxSizing,
    pub white_space: WhiteSpace,
    pub overflow_wrap: OverflowWrap,
    pub vertical_align: VerticalAlign,
    pub flex_direction: FlexDirection,
    pub flex_wrap: FlexWrap,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Dimension,
    pub row_gap: f32,
    pub column_gap: f32,
    pub grid_template_columns: Vec<TrackSize>,
    pub grid_template_rows: Vec<TrackSize>,
    pub grid_column_start: Option<i32>,
    pub grid_column_end: Option<i32>,
    pub grid_column_span: u16,
    pub grid_row_start: Option<i32>,
    pub grid_row_end: Option<i32>,
    pub grid_row_span: u16,
    pub grid_template_areas: Vec<Vec<Box<str>>>,
    pub grid_area_name: Option<Box<str>>,
    pub grid_auto_flow: GridAutoFlow,
    pub justify_items: AlignItems,
    pub justify_self: AlignSelf,
    pub justify_content: JustifyContent,
    pub align_items: AlignItems,
    pub align_self: AlignSelf,
    pub order: i32,
    /// Text generated by `content` for a pseudo-element box, after `attr()`
    /// and counters have been resolved.
    pub content: Option<String>,
    /// URL generated by `content: url(...)` for a pseudo-element box.
    pub content_image: Option<String>,
    pub(crate) pending_content: Option<Content>,
    pub(crate) counter_reset: Vec<CounterChange>,
    pub(crate) counter_increment: Vec<CounterChange>,
    /// Whether this element has `::before` or `::after` rules to generate.
    pub pseudo_element: bool,
    pub(crate) custom_properties: CustomPropertySet,
}

impl ComputedStyle {
    /// Returns the CSS initial values.
    pub fn initial() -> Self {
        Self {
            display: Display::Inline,
            position: Position::Static,
            float: FloatSide::None,
            clear: Clear::None,
            top: Dimension::Auto,
            right: Dimension::Auto,
            bottom: Dimension::Auto,
            left: Dimension::Auto,
            color: Color::BLACK,
            background_color: Color::TRANSPARENT,
            background_image: None,
            background_size: BackgroundSize::Auto,
            background_position: BackgroundPosition::default(),
            background_repeat: BackgroundRepeat::Repeat,
            mask_image: None,
            mask_size: BackgroundSize::Auto,
            mask_position: BackgroundPosition::default(),
            mask_repeat: BackgroundRepeat::Repeat,
            font_size: 16.0,
            font_weight: FontWeight::Normal,
            font_style: FontStyle::Normal,
            font_family: FontFamily::Generic(GenericFontFamily::SansSerif),
            line_height: LineHeight::Normal,
            line_clamp: None,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            text_transform: TextTransform::None,
            text_decoration: TextDecoration::NONE,
            width: Dimension::Auto,
            height: Dimension::Auto,
            min_width: Dimension::Auto,
            max_width: Dimension::Auto,
            max_height: MaxHeight::None,
            min_height: MinHeight::Auto,
            margin: Margins::ZERO,
            padding: Padding::ZERO,
            border_width: Edges::ZERO,
            border_style: BorderStyles::NONE,
            border_color: BorderColors::BLACK,
            border_radius: BorderRadius::default(),
            outline_width: 3.0,
            outline_style: BorderStyle::None,
            outline_color: Color::BLACK,
            outline_offset: 0.0,
            overflow: Overflow::Visible,
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            opacity: 1.0,
            visibility: Visibility::Visible,
            pointer_events: PointerEvents::Auto,
            z_index: None,
            object_fit: ObjectFit::Fill,
            object_position: BackgroundPosition {
                x: Dimension::Percent(50.0),
                y: Dimension::Percent(50.0),
            },
            aspect_ratio: None,
            box_shadow: Vec::new(),
            scroll_snap_type: ScrollSnapType::None,
            scroll_snap_align: ScrollSnapAlign::None,
            text_align: TextAlign::Left,
            text_indent: Dimension::Px(0.0),
            box_sizing: BoxSizing::ContentBox,
            white_space: WhiteSpace::Normal,
            overflow_wrap: OverflowWrap::Normal,
            vertical_align: VerticalAlign::Baseline,
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Dimension::Auto,
            row_gap: 0.0,
            column_gap: 0.0,
            grid_template_columns: Vec::new(),
            grid_template_rows: Vec::new(),
            grid_column_start: None,
            grid_column_end: None,
            grid_column_span: 1,
            grid_row_start: None,
            grid_row_end: None,
            grid_row_span: 1,
            grid_template_areas: Vec::new(),
            grid_area_name: None,
            grid_auto_flow: GridAutoFlow::Row,
            justify_items: AlignItems::Stretch,
            justify_self: AlignSelf::Auto,
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::Stretch,
            align_self: AlignSelf::Auto,
            order: 0,
            content: None,
            content_image: None,
            pending_content: None,
            counter_reset: Vec::new(),
            counter_increment: Vec::new(),
            pseudo_element: false,
            custom_properties: CustomPropertySet::default(),
        }
    }

    /// Builds a style that inherits from `parent`.
    pub(crate) fn inherited_from(parent: &Self) -> Self {
        Self {
            display: Display::Inline,
            position: Position::Static,
            float: FloatSide::None,
            clear: Clear::None,
            top: Dimension::Auto,
            right: Dimension::Auto,
            bottom: Dimension::Auto,
            left: Dimension::Auto,
            color: parent.color,
            background_color: Color::TRANSPARENT,
            background_image: None,
            background_size: BackgroundSize::Auto,
            background_position: BackgroundPosition::default(),
            background_repeat: BackgroundRepeat::Repeat,
            mask_image: None,
            mask_size: BackgroundSize::Auto,
            mask_position: BackgroundPosition::default(),
            mask_repeat: BackgroundRepeat::Repeat,
            font_size: parent.font_size,
            font_weight: parent.font_weight,
            font_style: parent.font_style,
            font_family: parent.font_family.clone(),
            line_height: parent.line_height,
            line_clamp: None,
            letter_spacing: parent.letter_spacing,
            word_spacing: parent.word_spacing,
            text_transform: parent.text_transform,
            text_decoration: TextDecoration::NONE,
            width: Dimension::Auto,
            height: Dimension::Auto,
            min_width: Dimension::Auto,
            max_width: Dimension::Auto,
            max_height: MaxHeight::None,
            min_height: MinHeight::Auto,
            margin: Margins::ZERO,
            padding: Padding::ZERO,
            border_width: Edges::ZERO,
            border_style: BorderStyles::NONE,
            border_color: BorderColors::BLACK,
            border_radius: BorderRadius::default(),
            outline_width: 3.0,
            outline_style: BorderStyle::None,
            outline_color: Color::BLACK,
            outline_offset: 0.0,
            overflow: Overflow::Visible,
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            opacity: 1.0,
            visibility: parent.visibility,
            pointer_events: parent.pointer_events,
            z_index: None,
            object_fit: ObjectFit::Fill,
            object_position: BackgroundPosition {
                x: Dimension::Percent(50.0),
                y: Dimension::Percent(50.0),
            },
            aspect_ratio: None,
            box_shadow: Vec::new(),
            scroll_snap_type: ScrollSnapType::None,
            scroll_snap_align: ScrollSnapAlign::None,
            text_align: parent.text_align,
            text_indent: parent.text_indent,
            box_sizing: BoxSizing::ContentBox,
            white_space: parent.white_space,
            overflow_wrap: parent.overflow_wrap,
            vertical_align: VerticalAlign::Baseline,
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Dimension::Auto,
            row_gap: 0.0,
            column_gap: 0.0,
            grid_template_columns: Vec::new(),
            grid_template_rows: Vec::new(),
            grid_column_start: None,
            grid_column_end: None,
            grid_column_span: 1,
            grid_row_start: None,
            grid_row_end: None,
            grid_row_span: 1,
            grid_template_areas: Vec::new(),
            grid_area_name: None,
            grid_auto_flow: GridAutoFlow::Row,
            justify_items: AlignItems::Stretch,
            justify_self: AlignSelf::Auto,
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::Stretch,
            align_self: AlignSelf::Auto,
            order: 0,
            // `content` is not inherited; a pseudo-element starts with no
            // generated text and only gets one from its own declarations.
            content: None,
            content_image: None,
            pending_content: None,
            counter_reset: Vec::new(),
            counter_increment: Vec::new(),
            pseudo_element: false,
            custom_properties: parent.custom_properties.clone(),
        }
    }

    /// Returns the effective border widths, or zero on sides not painted.
    pub fn border_edges(&self) -> Edges {
        let width = |style: BorderStyle, width: f32| {
            if style != BorderStyle::None {
                width
            } else {
                0.0
            }
        };
        Edges {
            top: width(self.border_style.top, self.border_width.top),
            right: width(self.border_style.right, self.border_width.right),
            bottom: width(self.border_style.bottom, self.border_width.bottom),
            left: width(self.border_style.left, self.border_width.left),
        }
    }

    fn set_border_width(&mut self, side: Side, value: f32) {
        match side {
            Side::Top => self.border_width.top = value,
            Side::Right => self.border_width.right = value,
            Side::Bottom => self.border_width.bottom = value,
            Side::Left => self.border_width.left = value,
        }
    }

    fn set_border_style(&mut self, side: Side, value: BorderStyle) {
        match side {
            Side::Top => self.border_style.top = value,
            Side::Right => self.border_style.right = value,
            Side::Bottom => self.border_style.bottom = value,
            Side::Left => self.border_style.left = value,
        }
    }

    fn set_border_color(&mut self, side: Side, value: Color) {
        match side {
            Side::Top => self.border_color.top = value,
            Side::Right => self.border_color.right = value,
            Side::Bottom => self.border_color.bottom = value,
            Side::Left => self.border_color.left = value,
        }
    }

    pub(crate) fn apply(
        &mut self,
        declaration: &Declaration,
        parent_font_size: f32,
        root_font_size: f32,
        line_height: &mut Option<LineHeightSpec>,
        letter_spacing: &mut Option<LetterSpacingSpec>,
    ) {
        match declaration {
            Declaration::Display(value) => self.display = *value,
            Declaration::Position(value) => self.position = *value,
            Declaration::Float(value) => self.float = *value,
            Declaration::Clear(value) => self.clear = *value,
            Declaration::Top(value) => self.top = *value,
            Declaration::Right(value) => self.right = *value,
            Declaration::Bottom(value) => self.bottom = *value,
            Declaration::Left(value) => self.left = *value,
            Declaration::Color(value) => self.color = *value,
            Declaration::BackgroundColor(value) => self.background_color = *value,
            Declaration::BackgroundImage(value) => self.background_image = value.clone(),
            Declaration::BackgroundSize(value) => self.background_size = *value,
            Declaration::BackgroundPosition(value) => self.background_position = *value,
            Declaration::BackgroundRepeat(value) => self.background_repeat = *value,
            Declaration::MaskImage(value) => self.mask_image = value.clone(),
            Declaration::MaskSize(value) => self.mask_size = *value,
            Declaration::MaskPosition(value) => self.mask_position = *value,
            Declaration::MaskRepeat(value) => self.mask_repeat = *value,
            Declaration::FontSize(value) => {
                self.font_size = value.resolve(parent_font_size, root_font_size);
            }
            Declaration::FontWeight(value) => self.font_weight = *value,
            Declaration::FontStyle(value) => self.font_style = *value,
            Declaration::FontFamily(value) => self.font_family = value.clone(),
            Declaration::LineHeight(value) => *line_height = Some(*value),
            Declaration::LineClamp(value) => self.line_clamp = *value,
            Declaration::LetterSpacing(value) => *letter_spacing = Some(*value),
            Declaration::WordSpacing(value) => self.word_spacing = *value,
            Declaration::TextTransform(value) => self.text_transform = *value,
            Declaration::TextDecoration(value) => self.text_decoration = *value,
            Declaration::Width(value) => self.width = *value,
            Declaration::Height(value) => self.height = *value,
            Declaration::MinWidth(value) => self.min_width = *value,
            Declaration::MaxWidth(value) => self.max_width = *value,
            Declaration::MaxHeight(value) => self.max_height = *value,
            Declaration::MinHeight(value) => self.min_height = *value,
            Declaration::Margin(value) => self.margin = *value,
            Declaration::MarginTop(value) => self.margin.top = *value,
            Declaration::MarginRight(value) => self.margin.right = *value,
            Declaration::MarginBottom(value) => self.margin.bottom = *value,
            Declaration::MarginLeft(value) => self.margin.left = *value,
            Declaration::Padding(value) => self.padding = **value,
            Declaration::PaddingTop(value) => self.padding.top = *value,
            Declaration::PaddingRight(value) => self.padding.right = *value,
            Declaration::PaddingBottom(value) => self.padding.bottom = *value,
            Declaration::PaddingLeft(value) => self.padding.left = *value,
            Declaration::Border {
                width,
                style,
                color,
            } => {
                self.border_width = Edges::all(*width);
                self.border_style = BorderStyles::all(*style);
                self.border_color = BorderColors::all(*color);
            }
            Declaration::BorderSide {
                side,
                width,
                style,
                color,
            } => {
                self.set_border_width(*side, *width);
                self.set_border_style(*side, *style);
                self.set_border_color(*side, *color);
            }
            Declaration::BorderSideWidth { side, width } => {
                self.set_border_width(*side, *width);
            }
            Declaration::BorderSideStyle { side, style } => {
                self.set_border_style(*side, *style);
            }
            Declaration::BorderSideColor { side, color } => {
                self.set_border_color(*side, *color);
            }
            Declaration::BorderWidth(value) => self.border_width = *value,
            Declaration::BorderStyle(value) => self.border_style = *value,
            Declaration::BorderColor(value) => self.border_color = *value,
            Declaration::BorderRadius(value) => self.border_radius = *value,
            Declaration::Outline {
                width,
                style,
                color,
            } => {
                self.outline_width = *width;
                self.outline_style = *style;
                self.outline_color = *color;
            }
            Declaration::OutlineOffset(value) => self.outline_offset = *value,
            Declaration::Overflow(value) => {
                self.overflow = *value;
                self.overflow_x = *value;
                self.overflow_y = *value;
            }
            Declaration::OverflowX(value) => self.overflow_x = *value,
            Declaration::OverflowY(value) => self.overflow_y = *value,
            Declaration::Opacity(value) => self.opacity = value.clamp(0.0, 1.0),
            Declaration::Visibility(value) => self.visibility = *value,
            Declaration::PointerEvents(value) => self.pointer_events = *value,
            Declaration::ZIndex(value) => self.z_index = *value,
            Declaration::ObjectFit(value) => self.object_fit = *value,
            Declaration::ObjectPosition(value) => self.object_position = *value,
            Declaration::AspectRatio(value) => self.aspect_ratio = *value,
            Declaration::BoxShadow(value) => self.box_shadow = value.clone(),
            Declaration::ScrollSnapType(value) => self.scroll_snap_type = *value,
            Declaration::ScrollSnapAlign(value) => self.scroll_snap_align = *value,
            Declaration::TextAlign(value) => self.text_align = *value,
            Declaration::TextIndent(value) => self.text_indent = *value,
            Declaration::BoxSizing(value) => self.box_sizing = *value,
            Declaration::WhiteSpace(value) => self.white_space = *value,
            Declaration::OverflowWrap(value) => self.overflow_wrap = *value,
            Declaration::VerticalAlign(value) => self.vertical_align = *value,
            Declaration::FlexDirection(value) => self.flex_direction = *value,
            Declaration::FlexWrap(value) => self.flex_wrap = *value,
            Declaration::FlexGrow(value) => self.flex_grow = *value,
            Declaration::FlexShrink(value) => self.flex_shrink = *value,
            Declaration::FlexBasis(value) => self.flex_basis = *value,
            Declaration::GridTemplateColumns(value) => {
                self.grid_template_columns.clone_from(value);
            }
            Declaration::GridTemplateRows(value) => {
                self.grid_template_rows.clone_from(value);
            }
            Declaration::GridColumn(value) => {
                self.grid_column_start = value.start;
                self.grid_column_end = value.end;
                self.grid_column_span = value.span;
                self.grid_area_name = None;
            }
            Declaration::GridRow(value) => {
                self.grid_row_start = value.start;
                self.grid_row_end = value.end;
                self.grid_row_span = value.span;
                self.grid_area_name = None;
            }
            Declaration::GridTemplateAreas(value) => {
                self.grid_template_areas.clone_from(value);
            }
            Declaration::GridAreaName(value) => {
                self.grid_area_name = Some(value.clone());
                self.grid_column_start = None;
                self.grid_column_end = None;
                self.grid_column_span = 1;
                self.grid_row_start = None;
                self.grid_row_end = None;
                self.grid_row_span = 1;
            }
            Declaration::GridAutoFlow(value) => self.grid_auto_flow = *value,
            Declaration::JustifyItems(value) => self.justify_items = *value,
            Declaration::JustifySelf(value) => self.justify_self = *value,
            Declaration::RowGap(value) => self.row_gap = *value,
            Declaration::ColumnGap(value) => self.column_gap = *value,
            Declaration::JustifyContent(value) => self.justify_content = *value,
            Declaration::AlignItems(value) => self.align_items = *value,
            Declaration::AlignSelf(value) => self.align_self = *value,
            // The parsed value is resolved against attributes and counters
            // once the element's position in the tree is known.
            Declaration::Content(value) => {
                self.content = None;
                self.content_image = None;
                self.pending_content = Some(value.clone());
            }
            Declaration::CounterReset(value) => self.counter_reset.clone_from(value),
            Declaration::CounterIncrement(value) => self.counter_increment.clone_from(value),
            Declaration::Order(value) => self.order = *value,
            Declaration::Custom(custom) => {
                let name = custom.name.as_ref();
                let value = custom.value.as_ref();
                if self.custom_properties.get(name) != Some(value) {
                    // Inherited maps are shared with the parent style. When the
                    // map is shared, add a small local layer instead of cloning
                    // the whole inherited table: `--tw-*`-style stylesheets can
                    // define thousands of variables on the root, and copying
                    // them into every element that overrides one is costly.
                    if let Some(props) = self.custom_properties.get_mut() {
                        props.insert(Arc::clone(&custom.name), Arc::clone(&custom.value));
                    } else {
                        let layered = self
                            .custom_properties
                            .layer(Arc::clone(&custom.name), Arc::clone(&custom.value));
                        self.custom_properties = layered;
                    }
                }
            }
            Declaration::Pending(custom) => {
                let name = custom.name.as_ref();
                let value = custom.value.as_ref();
                let Some(resolved) = substitute_vars(value, &self.custom_properties, 0) else {
                    return;
                };
                for declaration in
                    crate::stylesheet::parse_declaration_value(name, &resolved, root_font_size)
                {
                    self.apply(
                        &declaration,
                        parent_font_size,
                        root_font_size,
                        line_height,
                        letter_spacing,
                    );
                }
            }
        }
    }
}

impl Default for ComputedStyle {
    fn default() -> Self {
        Self::initial()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Declaration {
    Display(Display),
    Position(Position),
    Float(FloatSide),
    Clear(Clear),
    Top(Dimension),
    Right(Dimension),
    Bottom(Dimension),
    Left(Dimension),
    Color(Color),
    BackgroundColor(Color),
    BackgroundImage(Option<BackgroundImage>),
    BackgroundSize(BackgroundSize),
    BackgroundPosition(BackgroundPosition),
    BackgroundRepeat(BackgroundRepeat),
    MaskImage(Option<BackgroundImage>),
    MaskSize(BackgroundSize),
    MaskPosition(BackgroundPosition),
    MaskRepeat(BackgroundRepeat),
    FontSize(FontSizeSpec),
    FontWeight(FontWeight),
    FontStyle(FontStyle),
    FontFamily(FontFamily),
    LineHeight(LineHeightSpec),
    LineClamp(Option<u32>),
    LetterSpacing(LetterSpacingSpec),
    WordSpacing(f32),
    TextTransform(TextTransform),
    TextDecoration(TextDecoration),
    Width(Dimension),
    Height(Dimension),
    MinWidth(Dimension),
    MaxWidth(Dimension),
    MaxHeight(MaxHeight),
    MinHeight(MinHeight),
    Margin(Margins),
    MarginTop(MarginValue),
    MarginRight(MarginValue),
    MarginBottom(MarginValue),
    MarginLeft(MarginValue),
    Padding(Box<Padding>),
    PaddingTop(Dimension),
    PaddingRight(Dimension),
    PaddingBottom(Dimension),
    PaddingLeft(Dimension),
    Border {
        width: f32,
        style: BorderStyle,
        color: Color,
    },
    BorderSide {
        side: Side,
        width: f32,
        style: BorderStyle,
        color: Color,
    },
    BorderSideWidth {
        side: Side,
        width: f32,
    },
    BorderSideStyle {
        side: Side,
        style: BorderStyle,
    },
    BorderSideColor {
        side: Side,
        color: Color,
    },
    BorderWidth(Edges),
    BorderStyle(BorderStyles),
    BorderColor(BorderColors),
    BorderRadius(BorderRadius),
    Outline {
        width: f32,
        style: BorderStyle,
        color: Color,
    },
    OutlineOffset(f32),
    Overflow(Overflow),
    OverflowX(Overflow),
    OverflowY(Overflow),
    Opacity(f32),
    Visibility(Visibility),
    PointerEvents(PointerEvents),
    ZIndex(Option<i32>),
    ObjectFit(ObjectFit),
    ObjectPosition(BackgroundPosition),
    AspectRatio(Option<(f32, f32)>),
    BoxShadow(Vec<BoxShadow>),
    ScrollSnapType(ScrollSnapType),
    ScrollSnapAlign(ScrollSnapAlign),
    TextAlign(TextAlign),
    TextIndent(Dimension),
    BoxSizing(BoxSizing),
    WhiteSpace(WhiteSpace),
    OverflowWrap(OverflowWrap),
    VerticalAlign(VerticalAlign),
    FlexDirection(FlexDirection),
    FlexWrap(FlexWrap),
    FlexGrow(f32),
    FlexShrink(f32),
    FlexBasis(Dimension),
    GridTemplateColumns(Vec<TrackSize>),
    GridTemplateRows(Vec<TrackSize>),
    GridColumn(GridPlacement),
    GridRow(GridPlacement),
    GridTemplateAreas(Vec<Vec<Box<str>>>),
    GridAreaName(Box<str>),
    GridAutoFlow(GridAutoFlow),
    JustifyItems(AlignItems),
    JustifySelf(AlignSelf),
    RowGap(f32),
    ColumnGap(f32),
    JustifyContent(JustifyContent),
    AlignItems(AlignItems),
    AlignSelf(AlignSelf),
    Content(Content),
    CounterReset(Vec<CounterChange>),
    CounterIncrement(Vec<CounterChange>),
    Order(i32),
    Custom(Box<CustomDeclaration>),
    Pending(Box<CustomDeclaration>),
}

/// The raw name and value of a custom property or a declaration that still
/// contains `var()` or `rem` references.
///
/// This is boxed inside [`Declaration`] so the common typed variants stay
/// small; it is also the only variant that owns two strings.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CustomDeclaration {
    pub(crate) name: Arc<str>,
    pub(crate) value: Arc<str>,
}

/// Replaces `var(--name[, fallback])` references in `value`.
///
/// Returns `None` when a reference has no value and no fallback, or when
/// substitution exceeds the recursion limit. CSS custom property values are
/// substituted lazily so a value may reference properties declared later.
fn substitute_vars(value: &str, custom: &CustomProperties, depth: u32) -> Option<String> {
    if depth > 32 {
        return None;
    }

    let mut output = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = find_var_function(rest) {
        output.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        let end = find_closing_paren(after)?;
        let (name, fallback) = split_var_arguments(&after[..end]);
        if !name.starts_with("--") {
            return None;
        }

        let replacement = if let Some(replacement) = custom.get(name) {
            substitute_vars(replacement, custom, depth + 1)?
        } else {
            let fallback = fallback?;
            substitute_vars(fallback, custom, depth + 1)?
        };
        output.push_str(&replacement);
        rest = &after[end + 1..];
    }
    output.push_str(rest);
    Some(output)
}

fn find_var_function(value: &str) -> Option<usize> {
    let bytes = value.as_bytes();
    (0..bytes.len().saturating_sub(3))
        .find(|&index| bytes[index..index + 4].eq_ignore_ascii_case(b"var("))
}

fn find_closing_paren(input: &str) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut depth = 1;
    let mut quote = None;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(active) = quote {
            if byte == b'\\' {
                index += 1;
            } else if byte == active {
                quote = None;
            }
        } else {
            match byte {
                b'"' | b'\'' => quote = Some(byte),
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(index);
                    }
                }
                b'\\' => index += 1,
                _ => {}
            }
        }
        index += 1;
    }
    None
}

fn split_var_arguments(input: &str) -> (&str, Option<&str>) {
    let bytes = input.as_bytes();
    let mut depth = 0u32;
    let mut quote = None;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(active) = quote {
            if byte == b'\\' {
                index += 1;
            } else if byte == active {
                quote = None;
            }
        } else {
            match byte {
                b'"' | b'\'' => quote = Some(byte),
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth = depth.saturating_sub(1),
                b',' if depth == 0 => {
                    return (input[..index].trim(), Some(input[index + 1..].trim()));
                }
                b'\\' => index += 1,
                _ => {}
            }
        }
        index += 1;
    }
    (input.trim(), None)
}
