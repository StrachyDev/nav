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
use super::*;

pub(in crate::stylesheet) fn parse_border(
    input: &mut Parser<'_>,
) -> Result<Declaration, ParseError<()>> {
    let (width, style, color) = parse_border_parts(input)?;
    Ok(Declaration::Border {
        width,
        style,
        color,
    })
}

pub(in crate::stylesheet) fn parse_border_side_declaration(
    name: &str,
    input: &mut Parser<'_>,
) -> Result<Option<Vec<Declaration>>, ParseError<()>> {
    let lower = name.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("border-") else {
        return Ok(None);
    };
    let (side, component) = if let Some(side) = rest.strip_suffix("-width") {
        (side_from_name(side), Some(BorderComponent::Width))
    } else if let Some(side) = rest.strip_suffix("-style") {
        (side_from_name(side), Some(BorderComponent::Style))
    } else if let Some(side) = rest.strip_suffix("-color") {
        (side_from_name(side), Some(BorderComponent::Color))
    } else {
        (side_from_name(rest), None)
    };
    let Some(side) = side else {
        return Ok(None);
    };
    let declaration = match component {
        None => parse_border_side(input, side)?,
        Some(BorderComponent::Width) => Declaration::BorderSideWidth {
            side,
            width: parse_border_width_value(input)?,
        },
        Some(BorderComponent::Style) => Declaration::BorderSideStyle {
            side,
            style: parse_border_style(input)?,
        },
        Some(BorderComponent::Color) => Declaration::BorderSideColor {
            side,
            color: parse_color(input)?,
        },
    };
    Ok(Some(vec![declaration]))
}

pub(in crate::stylesheet) fn side_from_name(name: &str) -> Option<Side> {
    match name {
        "top" => Some(Side::Top),
        "right" => Some(Side::Right),
        "bottom" => Some(Side::Bottom),
        "left" => Some(Side::Left),
        _ => None,
    }
}

pub(in crate::stylesheet) fn parse_border_side(
    input: &mut Parser<'_>,
    side: Side,
) -> Result<Declaration, ParseError<()>> {
    let (width, style, color) = parse_border_parts(input)?;
    Ok(Declaration::BorderSide {
        side,
        width,
        style,
        color,
    })
}

pub(in crate::stylesheet) fn parse_border_parts(
    input: &mut Parser<'_>,
) -> Result<(f32, BorderStyle, Color), ParseError<()>> {
    let mut width = None;
    let mut style = None;
    let mut color = None;

    while !input.is_exhausted() {
        if width.is_none()
            && let Ok(value) = input.try_parse(|input| parse_border_width_value(input))
        {
            width = Some(value);
            continue;
        }
        if style.is_none()
            && let Ok(value) = input.try_parse(|input| parse_border_style(input))
        {
            style = Some(value);
            continue;
        }
        if color.is_none()
            && let Ok(value) = input.try_parse(|input| parse_color(input))
        {
            color = Some(value);
            continue;
        }
        return Err(ParseError::unexpected_token());
    }

    Ok((
        width.unwrap_or(3.0),
        style.unwrap_or(BorderStyle::None),
        color.unwrap_or(Color::BLACK),
    ))
}

pub(in crate::stylesheet) fn parse_outline(
    input: &mut Parser<'_>,
) -> Result<Declaration, ParseError<()>> {
    let mut width = None;
    let mut style = None;
    let mut color = None;

    while !input.is_exhausted() {
        if width.is_none()
            && let Ok(value) = input.try_parse(|input| parse_border_width_value(input))
        {
            width = Some(value);
            continue;
        }
        if style.is_none()
            && let Ok(value) = input.try_parse(|input| parse_border_style(input))
        {
            style = Some(value);
            continue;
        }
        if color.is_none()
            && let Ok(value) = input.try_parse(|input| parse_color(input))
        {
            color = Some(value);
            continue;
        }
        return Err(ParseError::unexpected_token());
    }

    Ok(Declaration::Outline {
        width: width.unwrap_or(3.0),
        style: style.unwrap_or(BorderStyle::None),
        color: color.unwrap_or(Color::BLACK),
    })
}

pub(in crate::stylesheet) fn parse_border_radius(
    input: &mut Parser<'_>,
) -> Result<BorderRadius, ParseError<()>> {
    let mut values = Vec::new();
    while !input.is_exhausted() {
        values.push(match input.next()? {
            Token::Dimension { value, unit, .. }
                if unit.eq_ignore_ascii_case("px") && *value >= 0.0 =>
            {
                *value
            }
            Token::Percentage { unit_value, .. } if *unit_value >= 0.0 => -*unit_value,
            Token::Number { value, .. } if *value == 0.0 => 0.0,
            _ => return Err(ParseError::unexpected_token()),
        });
        if values.len() > 4 {
            return Err(ParseError::unexpected_token());
        }
    }
    if values.is_empty() {
        return Err(ParseError::unexpected_token());
    }
    let values = match values.as_slice() {
        [a] => [*a, *a, *a, *a],
        [a, b] => [*a, *b, *a, *b],
        [a, b, c] => [*a, *b, *c, *b],
        [a, b, c, d] => [*a, *b, *c, *d],
        _ => unreachable!(),
    };
    Ok(BorderRadius {
        top_left: values[0],
        top_right: values[1],
        bottom_right: values[2],
        bottom_left: values[3],
    })
}

pub(in crate::stylesheet) fn parse_border_styles(
    input: &mut Parser<'_>,
) -> Result<BorderStyles, ParseError<()>> {
    let top = parse_border_style(input)?;
    let right = input
        .try_parse(|input| parse_border_style(input))
        .unwrap_or(top);
    let bottom = input
        .try_parse(|input| parse_border_style(input))
        .unwrap_or(top);
    let left = input
        .try_parse(|input| parse_border_style(input))
        .unwrap_or(right);
    input.expect_exhausted()?;

    Ok(BorderStyles {
        top,
        right,
        bottom,
        left,
    })
}

pub(in crate::stylesheet) fn parse_border_colors(
    input: &mut Parser<'_>,
) -> Result<BorderColors, ParseError<()>> {
    let top = parse_color(input)?;
    let right = input.try_parse(|input| parse_color(input)).unwrap_or(top);
    let bottom = input.try_parse(|input| parse_color(input)).unwrap_or(top);
    let left = input.try_parse(|input| parse_color(input)).unwrap_or(right);
    input.expect_exhausted()?;

    Ok(BorderColors {
        top,
        right,
        bottom,
        left,
    })
}

pub(in crate::stylesheet) fn parse_border_widths(
    input: &mut Parser<'_>,
) -> Result<Edges, ParseError<()>> {
    let top = parse_border_width_value(input)?;
    let right = input
        .try_parse(|input| parse_border_width_value(input))
        .unwrap_or(top);
    let bottom = input
        .try_parse(|input| parse_border_width_value(input))
        .unwrap_or(top);
    let left = input
        .try_parse(|input| parse_border_width_value(input))
        .unwrap_or(right);
    input.expect_exhausted()?;

    Ok(Edges {
        top,
        right,
        bottom,
        left,
    })
}

pub(in crate::stylesheet) fn parse_border_width_value(
    input: &mut Parser<'_>,
) -> Result<f32, ParseError<()>> {
    match input.next()? {
        Token::Dimension { value, unit, .. } if unit.eq_ignore_ascii_case("px") => {
            if *value >= 0.0 {
                Ok(*value)
            } else {
                Err(ParseError::unexpected_token())
            }
        }
        Token::Number { value, .. } if *value == 0.0 => Ok(0.0),
        Token::Ident(name) => {
            if name.eq_ignore_ascii_case("thin") {
                Ok(1.0)
            } else if name.eq_ignore_ascii_case("medium") {
                Ok(3.0)
            } else if name.eq_ignore_ascii_case("thick") {
                Ok(5.0)
            } else {
                Err(ParseError::unexpected_token())
            }
        }
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_border_style(
    input: &mut Parser<'_>,
) -> Result<BorderStyle, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "none" | "hidden" => Ok(BorderStyle::None),
        "solid" => Ok(BorderStyle::Solid),
        "dashed" => Ok(BorderStyle::Dashed),
        "dotted" => Ok(BorderStyle::Dotted),
        _ => Err(ParseError::unexpected_token()),
    }
}
