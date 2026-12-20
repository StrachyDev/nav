// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::sync::Arc;

use super::values::*;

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
    BorderCollapse(BorderCollapse),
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
pub(super) fn substitute_vars(
    value: &str,
    custom: &CustomProperties,
    depth: u32,
) -> Option<String> {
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
