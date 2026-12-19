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

pub(in crate::stylesheet) fn parse_inset_edges(
    input: &mut Parser<'_>,
) -> Result<(Dimension, Dimension, Dimension, Dimension), ParseError<()>> {
    let top = parse_dimension(input)?;
    let right = input.try_parse(parse_dimension).unwrap_or(top);
    let bottom = input.try_parse(parse_dimension).unwrap_or(top);
    let left = input.try_parse(parse_dimension).unwrap_or(right);
    input.expect_exhausted()?;
    Ok((top, right, bottom, left))
}

pub(in crate::stylesheet) fn parse_margins(
    input: &mut Parser<'_>,
) -> Result<Margins, ParseError<()>> {
    let top = parse_margin_value(input)?;
    let right = input
        .try_parse(|input| parse_margin_value(input))
        .unwrap_or(top);
    let bottom = input
        .try_parse(|input| parse_margin_value(input))
        .unwrap_or(top);
    let left = input
        .try_parse(|input| parse_margin_value(input))
        .unwrap_or(right);
    input.expect_exhausted()?;

    Ok(Margins {
        top,
        right,
        bottom,
        left,
    })
}

pub(in crate::stylesheet) fn parse_margin_value(
    input: &mut Parser<'_>,
) -> Result<MarginValue, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("auto"))
        .is_ok()
    {
        return Ok(MarginValue::Auto);
    }
    Ok(MarginValue::Px(parse_length(input)?))
}

/// Parses the `padding` shorthand, allowing percentages on every side.
///
/// Percentages resolve against the containing block width in layout, so they
/// must stay unresolved here.
pub(in crate::stylesheet) fn parse_padding_edges(
    input: &mut Parser<'_>,
) -> Result<Padding, ParseError<()>> {
    let top = parse_padding_value(input)?;
    let right = input.try_parse(parse_padding_value).unwrap_or(top);
    let bottom = input.try_parse(parse_padding_value).unwrap_or(top);
    let left = input.try_parse(parse_padding_value).unwrap_or(right);
    input.expect_exhausted()?;

    Ok(Padding {
        top,
        right,
        bottom,
        left,
    })
}

pub(in crate::stylesheet) fn parse_padding_value(
    input: &mut Parser<'_>,
) -> Result<Dimension, ParseError<()>> {
    let dimension = parse_non_negative_dimension(input)?;
    if dimension == Dimension::Auto {
        return Err(ParseError::unexpected_token());
    }
    Ok(dimension)
}

pub(in crate::stylesheet) fn parse_length(input: &mut Parser<'_>) -> Result<f32, ParseError<()>> {
    if let Ok(value) = input.try_parse(parse_math_px) {
        return Ok(value);
    }
    match input.next()? {
        Token::Dimension { value, unit, .. } if unit.eq_ignore_ascii_case("px") => Ok(*value),
        Token::Number { value, .. } if *value == 0.0 => Ok(0.0),
        _ => Err(ParseError::unexpected_token()),
    }
}

/// Parses a math function and converts it to pixels.
///
/// Percentages are rejected because the reference length is unknown while
/// parsing. Properties that accept percentages use [`parse_math_dimension`].
pub(in crate::stylesheet) fn parse_math_px(input: &mut Parser<'_>) -> Result<f32, ParseError<()>> {
    parse_math(input)?.into_px()
}

pub(in crate::stylesheet) fn parse_math_dimension(
    input: &mut Parser<'_>,
) -> Result<Dimension, ParseError<()>> {
    parse_math(input)?.into_dimension()
}

/// The maximum number of arguments kept for `min()` and `max()`.
pub(in crate::stylesheet) const MAX_MATH_ARGS: usize = 4;

/// Parses `calc()`, `min()`, `max()` or `clamp()`.
pub(in crate::stylesheet) fn parse_math(
    input: &mut Parser<'_>,
) -> Result<CalcValue, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_function_matching("calc"))
        .is_ok()
    {
        return input.parse_nested_block(parse_calc_sum);
    }
    if input
        .try_parse(|input| input.expect_function_matching("min"))
        .is_ok()
    {
        return input.parse_nested_block(|input| parse_math_args(input, MathOp::Min));
    }
    if input
        .try_parse(|input| input.expect_function_matching("max"))
        .is_ok()
    {
        return input.parse_nested_block(|input| parse_math_args(input, MathOp::Max));
    }
    if input
        .try_parse(|input| input.expect_function_matching("clamp"))
        .is_ok()
    {
        return input.parse_nested_block(|input| parse_math_args(input, MathOp::Clamp));
    }
    Err(ParseError::unexpected_token())
}

pub(in crate::stylesheet) fn parse_math_args(
    input: &mut Parser<'_>,
    op: MathOp,
) -> Result<CalcValue, ParseError<()>> {
    let args = input.parse_comma_separated(parse_calc_sum)?;
    let valid = if op == MathOp::Clamp {
        args.len() == 3
    } else {
        !args.is_empty() && args.len() <= MAX_MATH_ARGS
    };
    if !valid {
        return Err(ParseError::unexpected_token());
    }
    Ok(match op {
        MathOp::Min => CalcValue::Min(args),
        MathOp::Max => CalcValue::Max(args),
        MathOp::Clamp => CalcValue::Clamp(args),
    })
}

/// A value inside a math function.
///
/// Numbers are kept separate from lengths so multiplications such as
/// `calc(2 * 10px)` stay well typed. `min()`/`max()`/`clamp()` cannot be
/// combined with arithmetic; their arguments can use `calc()`.
#[derive(Clone, Debug)]
pub(in crate::stylesheet) enum CalcValue {
    Number(f32),
    Length { px: f32, percent: f32 },
    Min(Vec<CalcValue>),
    Max(Vec<CalcValue>),
    Clamp(Vec<CalcValue>),
}

impl CalcValue {
    pub(in crate::stylesheet) fn add(self, other: Self) -> Result<Self, ParseError<()>> {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => Ok(Self::Number(a + b)),
            (
                Self::Length {
                    px: ap,
                    percent: ac,
                },
                Self::Length {
                    px: bp,
                    percent: bc,
                },
            ) => Ok(Self::Length {
                px: ap + bp,
                percent: ac + bc,
            }),
            _ => Err(ParseError::unexpected_token()),
        }
    }

    pub(in crate::stylesheet) fn sub(self, other: Self) -> Result<Self, ParseError<()>> {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => Ok(Self::Number(a - b)),
            (
                Self::Length {
                    px: ap,
                    percent: ac,
                },
                Self::Length {
                    px: bp,
                    percent: bc,
                },
            ) => Ok(Self::Length {
                px: ap - bp,
                percent: ac - bc,
            }),
            _ => Err(ParseError::unexpected_token()),
        }
    }

    pub(in crate::stylesheet) fn mul(self, other: Self) -> Result<Self, ParseError<()>> {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => Ok(Self::Number(a * b)),
            (Self::Number(factor), Self::Length { px, percent })
            | (Self::Length { px, percent }, Self::Number(factor)) => Ok(Self::Length {
                px: px * factor,
                percent: percent * factor,
            }),
            _ => Err(ParseError::unexpected_token()),
        }
    }

    pub(in crate::stylesheet) fn div(self, other: Self) -> Result<Self, ParseError<()>> {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) if b != 0.0 => Ok(Self::Number(a / b)),
            (Self::Length { px, percent }, Self::Number(b)) if b != 0.0 => Ok(Self::Length {
                px: px / b,
                percent: percent / b,
            }),
            _ => Err(ParseError::unexpected_token()),
        }
    }

    fn into_px(self) -> Result<f32, ParseError<()>> {
        match self {
            Self::Number(0.0) => Ok(0.0),
            Self::Length { px, percent } if percent.abs() <= f32::EPSILON => Ok(px),
            Self::Min(args) => Ok(apply_math(MathOp::Min, &Self::resolve_all(args)?)),
            Self::Max(args) => Ok(apply_math(MathOp::Max, &Self::resolve_all(args)?)),
            Self::Clamp(args) if args.len() == 3 => {
                Ok(apply_math(MathOp::Clamp, &Self::resolve_all(args)?))
            }
            _ => Err(ParseError::unexpected_token()),
        }
    }

    pub(in crate::stylesheet) fn into_dimension(self) -> Result<Dimension, ParseError<()>> {
        match self {
            Self::Length { px, percent } => Ok(length_dimension(px, percent)),
            Self::Min(args) => math_dimension(MathOp::Min, args),
            Self::Max(args) => math_dimension(MathOp::Max, args),
            Self::Clamp(args) => math_dimension(MathOp::Clamp, args),
            Self::Number(_) => Err(ParseError::unexpected_token()),
        }
    }

    fn resolve_all(args: Vec<Self>) -> Result<Vec<f32>, ParseError<()>> {
        args.into_iter().map(Self::into_px).collect()
    }
}

pub(in crate::stylesheet) fn length_dimension(px: f32, percent: f32) -> Dimension {
    if percent.abs() <= f32::EPSILON {
        Dimension::Px(px)
    } else if px.abs() <= f32::EPSILON {
        Dimension::Percent(percent)
    } else {
        Dimension::Calc(CalcLength { px, percent })
    }
}
