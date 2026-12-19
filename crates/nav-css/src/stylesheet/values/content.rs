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

/// Parses the `content` property for `::before`/`::after` pseudo-elements.
///
/// A value is a sequence of literal strings, `attr()`, `counter()`,
/// `counters()` and `url()` atoms. `none` and `normal` alone mean no box;
/// other values are rejected so they cannot be mistaken for text.
pub(in crate::stylesheet) fn parse_content(
    input: &mut Parser<'_>,
) -> Result<Content, ParseError<()>> {
    let mut atoms = Vec::new();
    while let Ok(token) = input.next() {
        match token {
            Token::Ident(name)
                if atoms.is_empty()
                    && (name.eq_ignore_ascii_case("none")
                        || name.eq_ignore_ascii_case("normal")) =>
            {
                return Ok(Content::None);
            }
            Token::QuotedString(value) => atoms.push(ContentAtom::Text(value.to_string())),
            Token::UnquotedUrl(value) => atoms.push(ContentAtom::Image(value.to_string())),
            Token::Function(name) => {
                let name = name.to_ascii_lowercase();
                let atom = match name.as_str() {
                    "attr" => input.parse_nested_block(|input| {
                        Ok(ContentAtom::Attr(input.expect_ident()?.to_string()))
                    })?,
                    "counter" => input.parse_nested_block(parse_counter_atom)?,
                    "counters" => input.parse_nested_block(parse_counters_atom)?,
                    "url" => input.parse_nested_block(parse_content_url)?,
                    _ => return Err(ParseError::unexpected_token()),
                };
                atoms.push(atom);
            }
            _ => return Err(ParseError::unexpected_token()),
        }
    }
    Ok(if atoms.is_empty() {
        Content::None
    } else {
        Content::Atoms(atoms)
    })
}

pub(in crate::stylesheet) fn parse_counter_atom(
    input: &mut Parser<'_>,
) -> Result<ContentAtom, ParseError<()>> {
    let name = input.expect_ident()?.to_string();
    let style = if input.expect_comma().is_ok() {
        parse_counter_style(input)?
    } else {
        CounterStyle::Decimal
    };
    Ok(ContentAtom::Counter { name, style })
}

pub(in crate::stylesheet) fn parse_counters_atom(
    input: &mut Parser<'_>,
) -> Result<ContentAtom, ParseError<()>> {
    let name = input.expect_ident()?.to_string();
    input.expect_comma()?;
    let separator = match input.next()? {
        Token::QuotedString(value) => value.to_string(),
        _ => return Err(ParseError::unexpected_token()),
    };
    let style = if input.expect_comma().is_ok() {
        parse_counter_style(input)?
    } else {
        CounterStyle::Decimal
    };
    Ok(ContentAtom::Counters {
        name,
        separator,
        style,
    })
}

pub(in crate::stylesheet) fn parse_content_url(
    input: &mut Parser<'_>,
) -> Result<ContentAtom, ParseError<()>> {
    match input.next()? {
        Token::UnquotedUrl(value) | Token::QuotedString(value) => {
            Ok(ContentAtom::Image(value.to_string()))
        }
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_counter_style(
    input: &mut Parser<'_>,
) -> Result<CounterStyle, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "decimal" => Ok(CounterStyle::Decimal),
        "lower-alpha" | "lower-latin" => Ok(CounterStyle::LowerAlpha),
        "upper-alpha" | "upper-latin" => Ok(CounterStyle::UpperAlpha),
        "lower-roman" => Ok(CounterStyle::LowerRoman),
        "upper-roman" => Ok(CounterStyle::UpperRoman),
        "none" => Ok(CounterStyle::None),
        _ => Err(ParseError::unexpected_token()),
    }
}

/// Parses a whitespace- or comma-separated list of `counter-reset` and
/// `counter-increment` pairs. The integer defaults to `default_value`.
pub(in crate::stylesheet) fn parse_counter_changes(
    input: &mut Parser<'_>,
    default_value: i32,
) -> Result<Vec<CounterChange>, ParseError<()>> {
    let mut changes = Vec::new();
    while let Ok(token) = input.next() {
        match token {
            Token::Comma => {}
            Token::Ident(name) => {
                let name = name.to_string();
                if name.eq_ignore_ascii_case("none") && changes.is_empty() {
                    return Ok(Vec::new());
                }
                let value = input.try_parse(parse_integer).unwrap_or(default_value);
                changes.push(CounterChange { name, value });
            }
            _ => return Err(ParseError::unexpected_token()),
        }
    }
    Ok(changes)
}
