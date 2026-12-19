// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use cssparser::{ParseError, Parser, Token};

use super::*;

pub(super) fn parse_media_condition(
    input: &mut Parser<'_>,
) -> Result<MediaCondition, ParseError<()>> {
    let queries = input.parse_comma_separated(parse_media_query)?;
    Ok(MediaCondition { queries })
}

pub(super) fn parse_media_query(input: &mut Parser<'_>) -> Result<MediaQuery, ParseError<()>> {
    input.skip_whitespace();
    let mut media_type = None;
    let mut features = Vec::new();

    if let Ok(name) = input.try_parse(|input| input.expect_ident_cloned()) {
        input.skip_whitespace();
        let name = if name.eq_ignore_ascii_case("only") {
            input.expect_ident_cloned()?
        } else {
            name
        };
        media_type = Some(parse_media_type(&name));
        input.skip_whitespace();
        if input.is_exhausted() {
            return Ok(MediaQuery {
                media_type,
                features,
            });
        }
        input.expect_ident_matching("and")?;
        input.skip_whitespace();
    }

    loop {
        features.push(parse_media_feature_block(input)?);
        input.skip_whitespace();
        if input.is_exhausted() {
            break;
        }
        input.expect_ident_matching("and")?;
        input.skip_whitespace();
    }

    Ok(MediaQuery {
        media_type,
        features,
    })
}

pub(super) fn parse_media_type(name: &str) -> MediaType {
    if name.eq_ignore_ascii_case("all") {
        MediaType::All
    } else if name.eq_ignore_ascii_case("screen") {
        MediaType::Screen
    } else if name.eq_ignore_ascii_case("print") {
        MediaType::Print
    } else {
        MediaType::Unsupported
    }
}

pub(super) fn parse_media_feature_block(
    input: &mut Parser<'_>,
) -> Result<MediaFeature, ParseError<()>> {
    match input.next()? {
        Token::ParenthesisBlock => input.parse_nested_block(parse_media_feature),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(super) fn parse_media_feature(input: &mut Parser<'_>) -> Result<MediaFeature, ParseError<()>> {
    let name = input.expect_ident_cloned()?;
    input.expect_colon()?;
    input.skip_whitespace();

    if name.eq_ignore_ascii_case("prefers-color-scheme") {
        let value = input.expect_ident_cloned()?;
        input.skip_whitespace();
        input.expect_exhausted()?;
        return match value.to_ascii_lowercase().as_str() {
            "dark" => Ok(MediaFeature::PrefersColorScheme(true)),
            "light" => Ok(MediaFeature::PrefersColorScheme(false)),
            _ => Err(ParseError::unexpected_token()),
        };
    }

    let value = parse_non_negative_length(input)?;
    input.skip_whitespace();
    input.expect_exhausted()?;

    if name.eq_ignore_ascii_case("min-width") {
        Ok(MediaFeature::MinWidth(value))
    } else if name.eq_ignore_ascii_case("max-width") {
        Ok(MediaFeature::MaxWidth(value))
    } else {
        Err(ParseError::unexpected_token())
    }
}
