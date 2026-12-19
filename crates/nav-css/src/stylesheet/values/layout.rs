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

pub(in crate::stylesheet) fn parse_overflow(
    input: &mut Parser<'_>,
) -> Result<Overflow, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "visible" => Ok(Overflow::Visible),
        "hidden" | "clip" => Ok(Overflow::Hidden),
        "auto" => Ok(Overflow::Auto),
        "scroll" => Ok(Overflow::Scroll),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_scroll_snap_type(
    input: &mut Parser<'_>,
) -> Result<ScrollSnapType, ParseError<()>> {
    let axis = input.expect_ident()?.to_ascii_lowercase();
    if axis == "none" {
        return Ok(ScrollSnapType::None);
    }
    let strictness = if input
        .try_parse(|input| input.expect_ident_matching("mandatory"))
        .is_ok()
    {
        true
    } else if input
        .try_parse(|input| input.expect_ident_matching("proximity"))
        .is_ok()
    {
        false
    } else {
        return Err(ParseError::unexpected_token());
    };
    match (axis.as_str(), strictness) {
        ("x", true) => Ok(ScrollSnapType::XMandatory),
        ("x", false) => Ok(ScrollSnapType::XProximity),
        ("y", true) => Ok(ScrollSnapType::YMandatory),
        ("y", false) => Ok(ScrollSnapType::YProximity),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_scroll_snap_align(
    input: &mut Parser<'_>,
) -> Result<ScrollSnapAlign, ParseError<()>> {
    let first = input.expect_ident()?.to_ascii_lowercase();
    if first == "none" {
        return Ok(ScrollSnapAlign::None);
    }
    // The second alignment axis is parsed but this MVP currently stores the
    // inline-axis alignment only; shaped uses a single value.
    let second = input
        .try_parse(|input| input.expect_ident().map(|value| value.to_ascii_lowercase()))
        .ok();
    let value = second.as_deref().unwrap_or(&first);
    match value {
        "start" => Ok(ScrollSnapAlign::Start),
        "center" => Ok(ScrollSnapAlign::Center),
        "end" => Ok(ScrollSnapAlign::End),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_text_align(
    input: &mut Parser<'_>,
) -> Result<TextAlign, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "left" | "start" | "justify" => Ok(TextAlign::Left),
        "center" => Ok(TextAlign::Center),
        "right" | "end" => Ok(TextAlign::Right),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_box_sizing(
    input: &mut Parser<'_>,
) -> Result<BoxSizing, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "content-box" => Ok(BoxSizing::ContentBox),
        "border-box" => Ok(BoxSizing::BorderBox),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_white_space(
    input: &mut Parser<'_>,
) -> Result<WhiteSpace, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "normal" => Ok(WhiteSpace::Normal),
        "nowrap" => Ok(WhiteSpace::Nowrap),
        "pre" => Ok(WhiteSpace::Pre),
        "pre-wrap" => Ok(WhiteSpace::PreWrap),
        "pre-line" => Ok(WhiteSpace::PreLine),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_overflow_wrap(
    input: &mut Parser<'_>,
) -> Result<OverflowWrap, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "normal" => Ok(OverflowWrap::Normal),
        "anywhere" => Ok(OverflowWrap::Anywhere),
        "break-word" => Ok(OverflowWrap::BreakWord),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_word_break(
    input: &mut Parser<'_>,
) -> Result<Option<OverflowWrap>, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "normal" | "keep-all" => Ok(None),
        "break-all" => Ok(Some(OverflowWrap::BreakAll)),
        "break-word" => Ok(Some(OverflowWrap::Anywhere)),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_vertical_align(
    input: &mut Parser<'_>,
) -> Result<VerticalAlign, ParseError<()>> {
    if let Ok(name) =
        input.try_parse(|input| input.expect_ident().map(|name| name.to_ascii_lowercase()))
    {
        return match name.as_str() {
            "baseline" => Ok(VerticalAlign::Baseline),
            "middle" => Ok(VerticalAlign::Middle),
            "top" => Ok(VerticalAlign::Top),
            "bottom" => Ok(VerticalAlign::Bottom),
            "sub" => Ok(VerticalAlign::Sub),
            "super" => Ok(VerticalAlign::Super),
            _ => Err(ParseError::unexpected_token()),
        };
    }
    Ok(VerticalAlign::Length(parse_length(input)?))
}
