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

/// Parses `background-image`, limited to `none`, one `linear-gradient()`,
/// or one `url(...)`.
pub(in crate::stylesheet) fn parse_background_image(
    input: &mut Parser<'_>,
) -> Result<Option<BackgroundImage>, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("none"))
        .is_ok()
    {
        drain_rest_of_value(input);
        return Ok(None);
    }
    if let Ok(url) = input.try_parse(parse_css_url) {
        drain_rest_of_value(input);
        return Ok(Some(BackgroundImage::Url(url)));
    }
    let gradient = parse_linear_gradient(input)?;
    drain_rest_of_value(input);
    Ok(Some(BackgroundImage::Gradient(Box::new(gradient))))
}

/// Parses `background-size`: `cover`, `contain`, `auto`, or one/two lengths.
pub(in crate::stylesheet) fn parse_background_size(
    input: &mut Parser<'_>,
) -> Result<BackgroundSize, ParseError<()>> {
    if let Ok(keyword) = input
        .try_parse(|input| Ok::<String, ParseError<()>>(input.expect_ident()?.to_ascii_lowercase()))
    {
        match keyword.as_str() {
            "cover" => return Ok(BackgroundSize::Cover),
            "contain" => return Ok(BackgroundSize::Contain),
            _ => {}
        }
    }
    let width = parse_dimension(input)?;
    let height = input.try_parse(parse_dimension).unwrap_or(Dimension::Auto);
    if width == Dimension::Auto && height == Dimension::Auto {
        Ok(BackgroundSize::Auto)
    } else {
        Ok(BackgroundSize::Explicit(width, height))
    }
}

/// Parses one `background-repeat` keyword such as `no-repeat`.
pub(in crate::stylesheet) fn parse_repeat_keyword(
    input: &mut Parser<'_>,
) -> Result<BackgroundRepeat, ParseError<()>> {
    let keyword = input.expect_ident()?.to_ascii_lowercase();
    match keyword.as_str() {
        "repeat" | "space" | "round" => Ok(BackgroundRepeat::Repeat),
        "no-repeat" => Ok(BackgroundRepeat::NoRepeat),
        "repeat-x" => Ok(BackgroundRepeat::RepeatX),
        "repeat-y" => Ok(BackgroundRepeat::RepeatY),
        _ => Err(ParseError::unexpected_token()),
    }
}

/// Parses `background-repeat`, including the two-keyword form (`repeat
/// no-repeat` tiles horizontally only).
pub(in crate::stylesheet) fn parse_background_repeat(
    input: &mut Parser<'_>,
) -> Result<BackgroundRepeat, ParseError<()>> {
    let first = parse_repeat_keyword(input)?;
    if !matches!(first, BackgroundRepeat::Repeat | BackgroundRepeat::NoRepeat) {
        return Ok(first);
    }
    let Ok(second) = input.try_parse(parse_repeat_keyword) else {
        return Ok(first);
    };
    Ok(match (first, second) {
        (BackgroundRepeat::Repeat, BackgroundRepeat::NoRepeat) => BackgroundRepeat::RepeatX,
        (BackgroundRepeat::NoRepeat, BackgroundRepeat::Repeat) => BackgroundRepeat::RepeatY,
        (BackgroundRepeat::NoRepeat, BackgroundRepeat::NoRepeat) => BackgroundRepeat::NoRepeat,
        _ => BackgroundRepeat::Repeat,
    })
}

/// Which axis a parsed `background-position` component belongs to.
#[derive(Clone, Copy)]
pub(in crate::stylesheet) enum PositionAxis {
    XOnly,
    YOnly,
    Any,
}

/// Parses one `background-position` component: an edge/center keyword or a
/// length/percentage. Keywords resolve to percentages of the free space.
pub(in crate::stylesheet) fn parse_position_component(
    input: &mut Parser<'_>,
) -> Result<(PositionAxis, Dimension), ParseError<()>> {
    if let Ok(keyword) = input
        .try_parse(|input| Ok::<String, ParseError<()>>(input.expect_ident()?.to_ascii_lowercase()))
    {
        return match keyword.as_str() {
            "left" => Ok((PositionAxis::XOnly, Dimension::Percent(0.0))),
            "right" => Ok((PositionAxis::XOnly, Dimension::Percent(100.0))),
            "top" => Ok((PositionAxis::YOnly, Dimension::Percent(0.0))),
            "bottom" => Ok((PositionAxis::YOnly, Dimension::Percent(100.0))),
            "center" => Ok((PositionAxis::Any, Dimension::Percent(50.0))),
            _ => Err(ParseError::unexpected_token()),
        };
    }
    let dimension = parse_dimension(input)?;
    if dimension == Dimension::Auto {
        return Err(ParseError::unexpected_token());
    }
    Ok((PositionAxis::Any, dimension))
}

/// Assigns one or two position components to the x and y axes. An axis with
/// no component defaults to `center`, as in CSS.
pub(in crate::stylesheet) fn position_from_components(
    components: &[(PositionAxis, Dimension)],
) -> BackgroundPosition {
    let center = Dimension::Percent(50.0);
    let mut x = None;
    let mut y = None;
    for &(axis, value) in components {
        match axis {
            PositionAxis::XOnly => x = Some(value),
            PositionAxis::YOnly => y = Some(value),
            PositionAxis::Any => {}
        }
    }
    for &(axis, value) in components {
        if matches!(axis, PositionAxis::Any) {
            if x.is_none() {
                x = Some(value);
            } else if y.is_none() {
                y = Some(value);
            }
        }
    }
    BackgroundPosition {
        x: x.unwrap_or(center),
        y: y.unwrap_or(center),
    }
}

/// Parses `background-position` (one or two components).
pub(in crate::stylesheet) fn parse_background_position(
    input: &mut Parser<'_>,
) -> Result<BackgroundPosition, ParseError<()>> {
    let mut components = Vec::new();
    while components.len() < 2
        && let Ok(component) = input.try_parse(parse_position_component)
    {
        components.push(component);
    }
    if components.is_empty() {
        return Err(ParseError::unexpected_token());
    }
    drain_rest_of_value(input);
    Ok(position_from_components(&components))
}

/// Parses `box-shadow`: `none` or a comma-separated list of shadows, each
/// with two to four lengths (offset, offset, blur, spread), an optional
/// color, and an optional `inset` keyword, in any order.
pub(in crate::stylesheet) fn parse_box_shadow(
    input: &mut Parser<'_>,
) -> Result<Vec<BoxShadow>, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("none"))
        .is_ok()
    {
        return Ok(Vec::new());
    }
    let mut shadows = Vec::new();
    loop {
        let mut lengths: Vec<f32> = Vec::new();
        let mut color: Option<Color> = None;
        let mut inset = false;
        let mut saw_comma = false;
        while !input.is_exhausted() {
            if input.try_parse(|input| input.expect_comma()).is_ok() {
                saw_comma = true;
                break;
            }
            if input
                .try_parse(|input| input.expect_ident_matching("inset"))
                .is_ok()
            {
                inset = true;
                continue;
            }
            if let Ok(parsed) = input.try_parse(parse_color) {
                color = Some(parsed);
                continue;
            }
            lengths.push(parse_length(input)?);
            if lengths.len() > 4 {
                return Err(ParseError::unexpected_token());
            }
        }
        if lengths.len() < 2 {
            return Err(ParseError::unexpected_token());
        }
        let blur = lengths.get(2).copied().unwrap_or(0.0);
        if blur < 0.0 {
            return Err(ParseError::unexpected_token());
        }
        shadows.push(BoxShadow {
            offset_x: lengths[0],
            offset_y: lengths[1],
            blur,
            spread: lengths.get(3).copied().unwrap_or(0.0),
            color,
            inset,
        });
        if !saw_comma {
            break;
        }
    }
    Ok(shadows)
}

/// Parses `object-fit`.
pub(in crate::stylesheet) fn parse_object_fit(
    input: &mut Parser<'_>,
) -> Result<ObjectFit, ParseError<()>> {
    let keyword = input.expect_ident()?.to_ascii_lowercase();
    match keyword.as_str() {
        "fill" => Ok(ObjectFit::Fill),
        "contain" => Ok(ObjectFit::Contain),
        "cover" => Ok(ObjectFit::Cover),
        "none" => Ok(ObjectFit::None),
        "scale-down" => Ok(ObjectFit::ScaleDown),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_positive_number(
    input: &mut Parser<'_>,
) -> Result<f32, ParseError<()>> {
    match input.next()? {
        Token::Number { value, .. } if *value > 0.0 => Ok(*value),
        _ => Err(ParseError::unexpected_token()),
    }
}

/// Parses `aspect-ratio`: `auto`, a ratio (`16/9` or a bare number), or
/// `auto` followed by a ratio.
pub(in crate::stylesheet) fn parse_aspect_ratio(
    input: &mut Parser<'_>,
) -> Result<Option<(f32, f32)>, ParseError<()>> {
    let first = if input
        .try_parse(|input| input.expect_ident_matching("auto"))
        .is_ok()
    {
        match input.try_parse(parse_positive_number) {
            Ok(value) => value,
            Err(_) => return Ok(None),
        }
    } else {
        parse_positive_number(input)?
    };
    let has_slash = input
        .try_parse(|input| match input.next()? {
            Token::Delim('/') => Ok::<(), ParseError<()>>(()),
            _ => Err(ParseError::unexpected_token()),
        })
        .is_ok();
    if has_slash {
        Ok(Some((first, parse_positive_number(input)?)))
    } else {
        Ok(Some((first, 1.0)))
    }
}

/// Parses the `background` shorthand subset: an optional color, one image
/// (`url()` or `linear-gradient()`), an optional position with an optional
/// `/size`, and an optional repeat keyword, in any order. Only the first
/// layer of a comma-separated list is kept.
pub(in crate::stylesheet) fn parse_background_shorthand(
    input: &mut Parser<'_>,
) -> Result<Vec<Declaration>, ParseError<()>> {
    let mut color = Color::TRANSPARENT;
    let mut image: Option<BackgroundImage> = None;
    let mut size = BackgroundSize::Auto;
    let mut repeat = BackgroundRepeat::Repeat;
    let mut components: Vec<(PositionAxis, Dimension)> = Vec::new();
    let mut saw_anything = false;

    while !input.is_exhausted() {
        if input.try_parse(|input| input.expect_comma()).is_ok() {
            break;
        }
        if input
            .try_parse(|input| match input.next()? {
                Token::Delim('/') => Ok::<(), ParseError<()>>(()),
                _ => Err(ParseError::unexpected_token()),
            })
            .is_ok()
        {
            size = parse_background_size(input)?;
            saw_anything = true;
            continue;
        }
        if let Ok(url) = input.try_parse(parse_css_url) {
            image = Some(BackgroundImage::Url(url));
            saw_anything = true;
            continue;
        }
        if let Ok(gradient) = input.try_parse(parse_linear_gradient) {
            image = Some(BackgroundImage::Gradient(Box::new(gradient)));
            saw_anything = true;
            continue;
        }
        if input
            .try_parse(|input| input.expect_ident_matching("none"))
            .is_ok()
        {
            image = None;
            saw_anything = true;
            continue;
        }
        if let Ok(repeat_keyword) = input.try_parse(parse_repeat_keyword) {
            repeat = repeat_keyword;
            saw_anything = true;
            continue;
        }
        // Box origin/clip and attachment keywords do not change painting.
        if input
            .try_parse(|input| {
                let keyword = input.expect_ident()?.to_ascii_lowercase();
                match keyword.as_str() {
                    "border-box" | "padding-box" | "content-box" | "scroll" | "fixed" | "local" => {
                        Ok::<(), ParseError<()>>(())
                    }
                    _ => Err(ParseError::unexpected_token()),
                }
            })
            .is_ok()
        {
            saw_anything = true;
            continue;
        }
        if let Ok(parsed) = input.try_parse(parse_color) {
            color = parsed;
            saw_anything = true;
            continue;
        }
        if components.len() < 2
            && let Ok(component) = input.try_parse(parse_position_component)
        {
            components.push(component);
            saw_anything = true;
            continue;
        }
        break;
    }
    drain_rest_of_value(input);
    if !saw_anything {
        return Err(ParseError::unexpected_token());
    }
    Ok(vec![
        Declaration::BackgroundColor(color),
        Declaration::BackgroundImage(image),
        Declaration::BackgroundSize(size),
        Declaration::BackgroundPosition(if components.is_empty() {
            BackgroundPosition::default()
        } else {
            position_from_components(&components)
        }),
        Declaration::BackgroundRepeat(repeat),
    ])
}

pub(in crate::stylesheet) fn parse_linear_gradient(
    input: &mut Parser<'_>,
) -> Result<LinearGradient, ParseError<()>> {
    let Token::Function(name) = input.next()? else {
        return Err(ParseError::unexpected_token());
    };
    if !name.eq_ignore_ascii_case("linear-gradient") {
        return Err(ParseError::unexpected_token());
    }
    input.parse_nested_block(parse_linear_gradient_body)
}

pub(in crate::stylesheet) fn parse_linear_gradient_body(
    input: &mut Parser<'_>,
) -> Result<LinearGradient, ParseError<()>> {
    // `to bottom` is the default direction when no angle is given.
    let direction = input.try_parse(parse_gradient_direction).ok();
    if direction.is_some() {
        input.expect_comma()?;
    }
    let direction = direction.unwrap_or(GradientDirection::Angle(180.0));

    let mut raw: Vec<(Color, Vec<f32>)> = Vec::new();
    loop {
        let color = parse_color(input)?;
        let mut positions = Vec::new();
        while positions.len() < 2 {
            let Ok(position) = input.try_parse(parse_gradient_stop_position) else {
                break;
            };
            positions.push(position);
        }
        raw.push((color, positions));
        if input.is_exhausted() {
            break;
        }
        input.expect_comma()?;
        if input.is_exhausted() {
            return Err(ParseError::unexpected_token());
        }
    }

    // Expand stops that declare two positions into a hard color band.
    let mut stops: Vec<(Color, Option<f32>)> = Vec::new();
    for (color, positions) in raw {
        if positions.is_empty() {
            stops.push((color, None));
        } else {
            for position in positions {
                stops.push((color, Some(position)));
            }
        }
    }
    if stops.len() < 2 {
        return Err(ParseError::unexpected_token());
    }

    // The first and last stops default to the ends of the gradient line.
    if stops[0].1.is_none() {
        stops[0].1 = Some(0.0);
    }
    let last = stops.len() - 1;
    if stops[last].1.is_none() {
        stops[last].1 = Some(1.0);
    }

    // Spread the remaining unspecified stops evenly between their neighbours.
    let mut index = 0;
    while index < stops.len() {
        if stops[index].1.is_some() {
            index += 1;
            continue;
        }
        let start = index;
        while index < stops.len() && stops[index].1.is_none() {
            index += 1;
        }
        let previous = stops[start - 1].1.unwrap_or(0.0);
        let next = stops[index].1.unwrap_or(1.0);
        let steps = (index - start + 1) as f32;
        for (step, stop) in stops[start..index].iter_mut().enumerate() {
            stop.1 = Some(previous + (next - previous) * (step + 1) as f32 / steps);
        }
    }

    // CSS clamps stop positions to the line and keeps them monotonic.
    let mut previous = 0.0;
    let stops = stops
        .into_iter()
        .map(|(color, position)| {
            let position = position.unwrap_or(0.0).clamp(0.0, 1.0).max(previous);
            previous = position;
            GradientStop { color, position }
        })
        .collect();

    Ok(LinearGradient { direction, stops })
}

pub(in crate::stylesheet) fn parse_gradient_direction(
    input: &mut Parser<'_>,
) -> Result<GradientDirection, ParseError<()>> {
    if let Ok(angle) = input.try_parse(parse_gradient_angle) {
        return Ok(GradientDirection::Angle(angle));
    }
    input.expect_ident_matching("to")?;
    let first = input.expect_ident()?.to_ascii_lowercase();
    let mut sides = vec![first];
    if let Ok(second) = input.try_parse::<_, String, ParseError<()>>(|input| {
        Ok(input.expect_ident()?.to_ascii_lowercase())
    }) {
        sides.push(second);
    }
    if sides.len() > 2 {
        return Err(ParseError::unexpected_token());
    }

    let mut horizontal = None;
    let mut vertical = None;
    for side in sides {
        match side.as_str() {
            "left" if horizontal.is_none() => horizontal = Some(false),
            "right" if horizontal.is_none() => horizontal = Some(true),
            "top" if vertical.is_none() => vertical = Some(false),
            "bottom" if vertical.is_none() => vertical = Some(true),
            _ => return Err(ParseError::unexpected_token()),
        }
    }

    match (horizontal, vertical) {
        (Some(right), None) => Ok(GradientDirection::Angle(if right { 90.0 } else { 270.0 })),
        (None, Some(bottom)) => Ok(GradientDirection::Angle(if bottom { 180.0 } else { 0.0 })),
        (Some(right), Some(bottom)) => Ok(GradientDirection::Corner { right, bottom }),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_gradient_angle(
    input: &mut Parser<'_>,
) -> Result<f32, ParseError<()>> {
    match input.next()? {
        Token::Dimension { value, unit, .. } => {
            let degrees = if unit.eq_ignore_ascii_case("deg") {
                *value
            } else if unit.eq_ignore_ascii_case("grad") {
                *value * 0.9
            } else if unit.eq_ignore_ascii_case("rad") {
                value.to_degrees()
            } else if unit.eq_ignore_ascii_case("turn") {
                *value * 360.0
            } else {
                return Err(ParseError::unexpected_token());
            };
            Ok(degrees.rem_euclid(360.0))
        }
        Token::Number { value, .. } if *value == 0.0 => Ok(0.0),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_gradient_stop_position(
    input: &mut Parser<'_>,
) -> Result<f32, ParseError<()>> {
    match input.next()? {
        Token::Percentage { unit_value, .. } => Ok(*unit_value),
        Token::Number { value, .. } if *value == 0.0 => Ok(0.0),
        _ => Err(ParseError::unexpected_token()),
    }
}
