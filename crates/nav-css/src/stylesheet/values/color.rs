// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use cssparser::{ParseError, Parser, Token};

use crate::style::{
    AlignItems, AlignSelf, BackgroundImage, BackgroundPosition, BackgroundRepeat, BackgroundSize,
    BorderColors, BorderRadius, BorderStyle, BorderStyles, BoxShadow, BoxSizing, CalcLength, Clear,
    Color, Content, ContentAtom, CounterChange, CounterStyle, Declaration, Dimension, Display,
    Edges, FlexDirection, FlexWrap, FloatSide, FontSizeSpec, FontStyle, FontWeight,
    GenericFontFamily, GradientDirection, GradientStop, GridAutoFlow, GridPlacement,
    JustifyContent, LetterSpacingSpec, LineHeightSpec, LinearGradient, MarginValue, Margins,
    MathOp, MaxHeight, MinHeight, ObjectFit, Overflow, OverflowWrap, Padding, Position,
    ScrollSnapAlign, ScrollSnapType, Side, TextAlign, TextDecoration, TextTransform, TrackBreadth,
    TrackSize, VerticalAlign, WhiteSpace, apply_math,
};

use super::super::split_important;

pub(in crate::stylesheet) fn parse_position(
    input: &mut Parser<'_>,
) -> Result<Position, ParseError<()>> {
    let value = input.expect_ident()?.to_ascii_lowercase();
    match value.as_str() {
        "static" => Ok(Position::Static),
        "relative" => Ok(Position::Relative),
        "absolute" => Ok(Position::Absolute),
        "fixed" => Ok(Position::Fixed),
        "sticky" => Ok(Position::Sticky),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_float(
    input: &mut Parser<'_>,
) -> Result<FloatSide, ParseError<()>> {
    match input.expect_ident()?.to_ascii_lowercase().as_str() {
        "none" => Ok(FloatSide::None),
        "left" => Ok(FloatSide::Left),
        "right" => Ok(FloatSide::Right),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_clear(input: &mut Parser<'_>) -> Result<Clear, ParseError<()>> {
    match input.expect_ident()?.to_ascii_lowercase().as_str() {
        "none" => Ok(Clear::None),
        "left" => Ok(Clear::Left),
        "right" => Ok(Clear::Right),
        "both" => Ok(Clear::Both),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_display(
    input: &mut Parser<'_>,
) -> Result<Display, ParseError<()>> {
    let value = input.expect_ident()?;
    if value.eq_ignore_ascii_case("none") {
        Ok(Display::None)
    } else if value.eq_ignore_ascii_case("block") {
        Ok(Display::Block)
    } else if value.eq_ignore_ascii_case("inline") {
        Ok(Display::Inline)
    } else if value.eq_ignore_ascii_case("contents") {
        Ok(Display::Contents)
    } else if value.eq_ignore_ascii_case("inline-block") {
        Ok(Display::InlineBlock)
    } else if value.eq_ignore_ascii_case("inline-flex") {
        Ok(Display::InlineFlex)
    } else if value.eq_ignore_ascii_case("inline-grid") {
        Ok(Display::InlineGrid)
    } else if value.eq_ignore_ascii_case("table") {
        Ok(Display::Table)
    } else if value.eq_ignore_ascii_case("inline-table") {
        Ok(Display::InlineTable)
    } else if value.eq_ignore_ascii_case("table-row") {
        Ok(Display::TableRow)
    } else if value.eq_ignore_ascii_case("table-row-group") {
        Ok(Display::TableRowGroup)
    } else if value.eq_ignore_ascii_case("table-header-group") {
        Ok(Display::TableHeaderGroup)
    } else if value.eq_ignore_ascii_case("table-footer-group") {
        Ok(Display::TableFooterGroup)
    } else if value.eq_ignore_ascii_case("table-cell") {
        Ok(Display::TableCell)
    } else if value.eq_ignore_ascii_case("table-column") {
        Ok(Display::TableColumn)
    } else if value.eq_ignore_ascii_case("table-column-group") {
        Ok(Display::TableColumnGroup)
    } else if value.eq_ignore_ascii_case("flex") {
        Ok(Display::Flex)
    } else if value.eq_ignore_ascii_case("grid") {
        Ok(Display::Grid)
    } else if value.eq_ignore_ascii_case("list-item") {
        Ok(Display::ListItem)
    } else if value.eq_ignore_ascii_case("flow-root") {
        Ok(Display::Block)
    } else if value.eq_ignore_ascii_case("box") || value.eq_ignore_ascii_case("-webkit-box") {
        // Legacy flexbox container. Treat it as a block so descendants are
        // blockified; `-webkit-line-clamp` relies on this.
        Ok(Display::Block)
    } else {
        Err(ParseError::unexpected_token())
    }
}

pub(in crate::stylesheet) fn parse_color(input: &mut Parser<'_>) -> Result<Color, ParseError<()>> {
    match input.next()? {
        Token::Ident(name) => {
            if name.eq_ignore_ascii_case("transparent") {
                Ok(Color::TRANSPARENT)
            } else {
                let lowercase = name.to_ascii_lowercase();
                let (red, green, blue) = cssparser::color::parse_named_color(&lowercase)
                    .map_err(|()| ParseError::unexpected_token())?;
                Ok(Color::rgb(red, green, blue))
            }
        }
        Token::IDHash(hash) | Token::Hash(hash) => {
            let (red, green, blue, alpha) = cssparser::color::parse_hash_color(hash.as_bytes())
                .map_err(|()| ParseError::unexpected_token())?;
            Ok(Color::rgba(red, green, blue, alpha))
        }
        Token::Function(name) => {
            let name = name.to_ascii_lowercase();
            input.parse_nested_block(|input| parse_color_function(&name, input))
        }
        _ => Err(ParseError::unexpected_token()),
    }
}

/// Parses the inside of an `rgb()` or `rgba()` function.
///
/// Both the legacy comma-separated syntax and the modern whitespace-separated
/// syntax with an optional `/ alpha` part are accepted.
pub(in crate::stylesheet) fn parse_color_function(
    name: &str,
    input: &mut Parser<'_>,
) -> Result<Color, ParseError<()>> {
    if !name.eq_ignore_ascii_case("rgb") && !name.eq_ignore_ascii_case("rgba") {
        return Err(ParseError::unexpected_token());
    }

    let red = parse_color_channel(input)?;
    let comma_separated = input.try_parse(|input| input.expect_comma()).is_ok();
    let green = parse_color_channel(input)?;
    if comma_separated {
        input.expect_comma()?;
    }
    let blue = parse_color_channel(input)?;

    let has_alpha = if comma_separated {
        input.try_parse(|input| input.expect_comma()).is_ok()
    } else {
        input.try_parse(|input| input.expect_delim('/')).is_ok()
    };
    let alpha = if has_alpha {
        parse_color_alpha(input)?
    } else {
        1.0
    };
    input.expect_exhausted()?;

    Ok(Color::rgba(red, green, blue, alpha))
}

pub(in crate::stylesheet) fn parse_color_channel(
    input: &mut Parser<'_>,
) -> Result<u8, ParseError<()>> {
    match input.next()? {
        Token::Number { value, .. } => Ok(value.clamp(0.0, 255.0).round() as u8),
        Token::Percentage { unit_value, .. } => {
            Ok((unit_value.clamp(0.0, 1.0) * 255.0).round() as u8)
        }
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_color_alpha(
    input: &mut Parser<'_>,
) -> Result<f32, ParseError<()>> {
    match input.next()? {
        Token::Number { value, .. } => Ok(value.clamp(0.0, 1.0)),
        Token::Percentage { unit_value, .. } => Ok(unit_value.clamp(0.0, 1.0)),
        _ => Err(ParseError::unexpected_token()),
    }
}

/// Parses a CSS `url(...)` token (quoted or unquoted) into its address.
pub(in crate::stylesheet) fn parse_css_url(
    input: &mut Parser<'_>,
) -> Result<String, ParseError<()>> {
    match input.next()? {
        Token::UnquotedUrl(value) => Ok(value.to_string()),
        Token::Function(name) if name.eq_ignore_ascii_case("url") => {
            input.parse_nested_block(|input| match input.next()? {
                Token::UnquotedUrl(value) | Token::QuotedString(value) => Ok(value.to_string()),
                _ => Err(ParseError::unexpected_token()),
            })
        }
        _ => Err(ParseError::unexpected_token()),
    }
}

/// Discards the rest of a value, for the layers after the first one of a
/// multi-layer background (only the first layer is painted).
pub(in crate::stylesheet) fn drain_rest_of_value(input: &mut Parser<'_>) {
    while input.next().is_ok() {}
}
