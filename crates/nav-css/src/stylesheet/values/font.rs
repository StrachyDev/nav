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

pub(in crate::stylesheet) fn parse_font_size(
    input: &mut Parser<'_>,
) -> Result<FontSizeSpec, ParseError<()>> {
    match input.next()? {
        Token::Dimension { value, unit, .. } if *value >= 0.0 => {
            if unit.eq_ignore_ascii_case("px") {
                Ok(FontSizeSpec::Px(*value))
            } else if unit.eq_ignore_ascii_case("em") {
                Ok(FontSizeSpec::Em(*value))
            } else if unit.eq_ignore_ascii_case("rem") {
                Ok(FontSizeSpec::Rem(*value))
            } else {
                Err(ParseError::unexpected_token())
            }
        }
        Token::Percentage { unit_value, .. } if *unit_value >= 0.0 => {
            Ok(FontSizeSpec::Percent(unit_value * 100.0))
        }
        Token::Number { value, .. } if *value == 0.0 => Ok(FontSizeSpec::Px(0.0)),
        Token::Ident(name) if name.eq_ignore_ascii_case("medium") => Ok(FontSizeSpec::Px(16.0)),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_line_height(
    input: &mut Parser<'_>,
) -> Result<LineHeightSpec, ParseError<()>> {
    match input.next()? {
        Token::Ident(name) if name.eq_ignore_ascii_case("normal") => Ok(LineHeightSpec::Normal),
        Token::Number { value, .. } if *value >= 0.0 => Ok(LineHeightSpec::Number(*value)),
        Token::Dimension { value, unit, .. } if *value >= 0.0 => {
            if unit.eq_ignore_ascii_case("px") {
                Ok(LineHeightSpec::Px(*value))
            } else if unit.eq_ignore_ascii_case("em") {
                Ok(LineHeightSpec::Em(*value))
            } else if unit.eq_ignore_ascii_case("rem") {
                Ok(LineHeightSpec::Rem(*value))
            } else {
                Err(ParseError::unexpected_token())
            }
        }
        Token::Percentage { unit_value, .. } if *unit_value >= 0.0 => {
            Ok(LineHeightSpec::Percent(unit_value * 100.0))
        }
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_letter_spacing(
    input: &mut Parser<'_>,
) -> Result<LetterSpacingSpec, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("normal"))
        .is_ok()
    {
        return Ok(LetterSpacingSpec::Px(0.0));
    }
    match input.next()? {
        Token::Dimension { value, unit, .. } => {
            if unit.eq_ignore_ascii_case("px") {
                Ok(LetterSpacingSpec::Px(*value))
            } else if unit.eq_ignore_ascii_case("em") {
                Ok(LetterSpacingSpec::Em(*value))
            } else if unit.eq_ignore_ascii_case("rem") {
                Ok(LetterSpacingSpec::Rem(*value))
            } else {
                Err(ParseError::unexpected_token())
            }
        }
        Token::Number { value, .. } if *value == 0.0 => Ok(LetterSpacingSpec::Px(0.0)),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_word_spacing(
    input: &mut Parser<'_>,
) -> Result<f32, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("normal"))
        .is_ok()
    {
        return Ok(0.0);
    }
    parse_length(input)
}

pub(in crate::stylesheet) fn parse_text_transform(
    input: &mut Parser<'_>,
) -> Result<TextTransform, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "none" => Ok(TextTransform::None),
        "uppercase" => Ok(TextTransform::Uppercase),
        "lowercase" => Ok(TextTransform::Lowercase),
        "capitalize" => Ok(TextTransform::Capitalize),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_text_decoration_line(
    input: &mut Parser<'_>,
) -> Result<TextDecoration, ParseError<()>> {
    let mut decoration = TextDecoration::NONE;
    let mut seen = false;
    while !input.is_exhausted() {
        let name = input.expect_ident()?.to_ascii_lowercase();
        seen = true;
        match name.as_str() {
            "none" => decoration = TextDecoration::NONE,
            "underline" => decoration.underline = true,
            "overline" => decoration.overline = true,
            "line-through" => decoration.line_through = true,
            _ => return Err(ParseError::unexpected_token()),
        }
    }
    if !seen {
        return Err(ParseError::unexpected_token());
    }
    Ok(decoration)
}

pub(in crate::stylesheet) fn parse_text_decoration(
    input: &mut Parser<'_>,
) -> Result<TextDecoration, ParseError<()>> {
    let mut decoration = TextDecoration::NONE;
    let mut seen = false;
    while !input.is_exhausted() {
        // Colors are accepted in the shorthand but the decoration uses the
        // text color, so the parsed value is deliberately discarded.
        if input.try_parse(|input| parse_color(input)).is_ok() {
            seen = true;
            continue;
        }
        let name = input.expect_ident()?.to_ascii_lowercase();
        seen = true;
        match name.as_str() {
            "none" => decoration = TextDecoration::NONE,
            "underline" => decoration.underline = true,
            "overline" => decoration.overline = true,
            "line-through" => decoration.line_through = true,
            // Line styles do not change the simple solid decoration lines.
            "solid" | "double" | "dotted" | "dashed" | "wavy" | "auto" => {}
            _ => return Err(ParseError::unexpected_token()),
        }
    }
    if !seen {
        return Err(ParseError::unexpected_token());
    }
    Ok(decoration)
}

pub(in crate::stylesheet) fn parse_font_style(
    input: &mut Parser<'_>,
) -> Result<FontStyle, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "normal" => Ok(FontStyle::Normal),
        "italic" | "oblique" => Ok(FontStyle::Italic),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_font_family(
    input: &mut Parser<'_>,
) -> Result<crate::style::FontFamily, ParseError<()>> {
    use crate::style::{FontFamily, GenericFontFamily, as_generic_family};
    let mut names: Vec<Box<str>> = Vec::new();
    let mut generic = GenericFontFamily::SansSerif;
    let mut saw_generic = false;
    let mut saw_any = false;
    loop {
        input.skip_whitespace();
        let name = match input.next() {
            Ok(Token::Ident(value)) => {
                let mut name = value.to_string();
                while let Ok(next) = input.try_parse(|input| input.expect_ident_cloned()) {
                    name.push(' ');
                    name.push_str(&next);
                }
                name
            }
            Ok(Token::QuotedString(value)) => value.to_string(),
            Ok(Token::Comma) => continue,
            Ok(_) => return Err(ParseError::unexpected_token()),
            Err(_) => break,
        };
        saw_any = true;
        if let Some(family) = as_generic_family(&name) {
            generic = family;
            saw_generic = true;
        } else {
            names.push(name.trim().into());
        }
        let _ = input.try_parse(|input| -> Result<(), ParseError<()>> {
            input.expect_comma()?;
            Ok(())
        });
    }
    if !saw_any {
        return Err(ParseError::unexpected_token());
    }
    Ok(match names.len() {
        0 => FontFamily::Generic(generic),
        1 if !saw_generic => FontFamily::Named(names.pop().expect("one name")),
        _ => FontFamily::Stack(names.into_boxed_slice(), generic),
    })
}

pub(in crate::stylesheet) fn parse_font_weight(
    input: &mut Parser<'_>,
) -> Result<FontWeight, ParseError<()>> {
    match input.next()? {
        Token::Ident(name) if name.eq_ignore_ascii_case("normal") => Ok(FontWeight::Normal),
        Token::Ident(name) if name.eq_ignore_ascii_case("bold") => Ok(FontWeight::Bold),
        Token::Number { value, .. } => {
            if *value >= 700.0 {
                Ok(FontWeight::Bold)
            } else {
                Ok(FontWeight::Normal)
            }
        }
        _ => Err(ParseError::unexpected_token()),
    }
}
