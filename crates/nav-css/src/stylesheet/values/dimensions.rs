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

pub(in crate::stylesheet) fn math_dimension(
    op: MathOp,
    args: Vec<CalcValue>,
) -> Result<Dimension, ParseError<()>> {
    let valid = if op == MathOp::Clamp {
        args.len() == 3
    } else {
        !args.is_empty() && args.len() <= MAX_MATH_ARGS
    };
    if !valid {
        return Err(ParseError::unexpected_token());
    }

    let count = args.len();
    let mut values = [CalcLength::default(); MAX_MATH_ARGS];
    for (slot, arg) in values.iter_mut().zip(args) {
        *slot = match arg {
            CalcValue::Length { px, percent } => CalcLength { px, percent },
            _ => return Err(ParseError::unexpected_token()),
        };
    }

    let all_px = values[..count]
        .iter()
        .all(|value| value.percent.abs() <= f32::EPSILON);
    let all_percent = values[..count]
        .iter()
        .all(|value| value.px.abs() <= f32::EPSILON);
    if all_px || all_percent {
        let resolved: Vec<f32> = values[..count]
            .iter()
            .map(|value| if all_px { value.px } else { value.percent })
            .collect();
        let result = apply_math(op, &resolved);
        return Ok(if all_px {
            Dimension::Px(result)
        } else {
            Dimension::Percent(result)
        });
    }

    Ok(Dimension::Math {
        op,
        args: values,
        count: count as u8,
    })
}

pub(in crate::stylesheet) fn parse_calc_sum(
    input: &mut Parser<'_>,
) -> Result<CalcValue, ParseError<()>> {
    let mut value = parse_calc_product(input)?;
    while let Some(operator) = parse_calc_add_operator(input) {
        let rhs = parse_calc_product(input)?;
        value = match operator {
            '+' => value.add(rhs)?,
            '-' => value.sub(rhs)?,
            _ => unreachable!(),
        };
    }
    Ok(value)
}

pub(in crate::stylesheet) fn parse_calc_add_operator(input: &mut Parser<'_>) -> Option<char> {
    if input.try_parse(|input| input.expect_delim('+')).is_ok() {
        Some('+')
    } else if input.try_parse(|input| input.expect_delim('-')).is_ok() {
        Some('-')
    } else {
        None
    }
}

pub(in crate::stylesheet) fn parse_calc_product(
    input: &mut Parser<'_>,
) -> Result<CalcValue, ParseError<()>> {
    let mut value = parse_calc_value(input)?;
    loop {
        if input.try_parse(|input| input.expect_delim('*')).is_ok() {
            value = value.mul(parse_calc_value(input)?)?;
        } else if input.try_parse(|input| input.expect_delim('/')).is_ok() {
            value = value.div(parse_calc_value(input)?)?;
        } else {
            break;
        }
    }
    Ok(value)
}

pub(in crate::stylesheet) fn parse_calc_value(
    input: &mut Parser<'_>,
) -> Result<CalcValue, ParseError<()>> {
    if let Ok(value) = input.try_parse(parse_math) {
        return Ok(value);
    }
    if input
        .try_parse(|input| input.expect_parenthesis_block())
        .is_ok()
    {
        return input.parse_nested_block(parse_calc_sum);
    }
    match input.next()? {
        Token::Number { value, .. } => Ok(CalcValue::Number(*value)),
        Token::Dimension { value, unit, .. } if unit.eq_ignore_ascii_case("px") => {
            Ok(CalcValue::Length {
                px: *value,
                percent: 0.0,
            })
        }
        Token::Percentage { unit_value, .. } => Ok(CalcValue::Length {
            px: 0.0,
            percent: *unit_value * 100.0,
        }),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_non_negative_length(
    input: &mut Parser<'_>,
) -> Result<f32, ParseError<()>> {
    let value = parse_length(input)?;
    if value >= 0.0 {
        Ok(value)
    } else {
        Err(ParseError::unexpected_token())
    }
}

pub(in crate::stylesheet) fn parse_dimension(
    input: &mut Parser<'_>,
) -> Result<Dimension, ParseError<()>> {
    if let Ok(dimension) = input.try_parse(parse_math_dimension) {
        return Ok(dimension);
    }
    if input
        .try_parse(|input| input.expect_ident_matching("auto"))
        .is_ok()
    {
        return Ok(Dimension::Auto);
    }
    if input
        .try_parse(|input| input.expect_ident_matching("min-content"))
        .is_ok()
    {
        return Ok(Dimension::MinContent);
    }
    if input
        .try_parse(|input| input.expect_ident_matching("max-content"))
        .is_ok()
    {
        return Ok(Dimension::MaxContent);
    }
    if input
        .try_parse(|input| input.expect_ident_matching("fit-content"))
        .is_ok()
    {
        return Ok(Dimension::MaxContent);
    }
    if input
        .try_parse(|input| input.expect_function_matching("fit-content"))
        .is_ok()
    {
        // Approximate fit-content(<len-percentage>) as max-content for now.
        return input.parse_nested_block(|input| {
            let _ = parse_dimension(input)?;
            Ok(Dimension::MaxContent)
        });
    }
    if let Ok(percent) = input.try_parse(|input| input.expect_percentage()) {
        return Ok(Dimension::Percent(percent * 100.0));
    }
    Ok(Dimension::Px(parse_length(input)?))
}

pub(in crate::stylesheet) fn parse_non_negative_dimension(
    input: &mut Parser<'_>,
) -> Result<Dimension, ParseError<()>> {
    let dimension = parse_dimension(input)?;
    let valid = match dimension {
        Dimension::Px(value) | Dimension::Percent(value) => value >= 0.0,
        Dimension::Calc(_)
        | Dimension::Math { .. }
        | Dimension::Auto
        | Dimension::MinContent
        | Dimension::MaxContent => true,
    };
    if valid {
        Ok(dimension)
    } else {
        Err(ParseError::unexpected_token())
    }
}

pub(in crate::stylesheet) fn parse_max_width(
    input: &mut Parser<'_>,
) -> Result<Dimension, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("none"))
        .is_ok()
    {
        return Ok(Dimension::Auto);
    }
    let dimension = parse_non_negative_dimension(input)?;
    if dimension == Dimension::Auto {
        return Err(ParseError::unexpected_token());
    }
    Ok(dimension)
}

pub(in crate::stylesheet) fn parse_max_height(
    input: &mut Parser<'_>,
) -> Result<MaxHeight, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("none"))
        .is_ok()
    {
        return Ok(MaxHeight::None);
    }
    if let Ok(value) = input.try_parse(parse_math_px) {
        return if value >= 0.0 {
            Ok(MaxHeight::Px(value))
        } else {
            Err(ParseError::unexpected_token())
        };
    }
    match input.next()? {
        Token::Dimension { value, unit, .. }
            if *value >= 0.0 && unit.eq_ignore_ascii_case("px") =>
        {
            Ok(MaxHeight::Px(*value))
        }
        Token::Dimension { value, unit, .. }
            if *value >= 0.0 && unit.eq_ignore_ascii_case("vh") =>
        {
            Ok(MaxHeight::Vh(*value))
        }
        Token::Number { value, .. } if *value == 0.0 => Ok(MaxHeight::Px(0.0)),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_min_height(
    input: &mut Parser<'_>,
) -> Result<MinHeight, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("auto"))
        .is_ok()
    {
        return Ok(MinHeight::Auto);
    }
    if let Ok(value) = input.try_parse(parse_math_px) {
        return if value >= 0.0 {
            Ok(MinHeight::Px(value))
        } else {
            Err(ParseError::unexpected_token())
        };
    }
    match input.next()? {
        Token::Dimension { value, unit, .. }
            if *value >= 0.0 && unit.eq_ignore_ascii_case("px") =>
        {
            Ok(MinHeight::Px(*value))
        }
        Token::Dimension { value, unit, .. }
            if *value >= 0.0 && unit.eq_ignore_ascii_case("vh") =>
        {
            Ok(MinHeight::Vh(*value))
        }
        Token::Number { value, .. } if *value == 0.0 => Ok(MinHeight::Px(0.0)),
        _ => Err(ParseError::unexpected_token()),
    }
}

#[derive(Clone, Copy)]
pub(in crate::stylesheet) enum BorderComponent {
    Width,
    Style,
    Color,
}
