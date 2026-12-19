// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, Token,
};

use super::*;

pub(super) fn parse_font_face_block(input: &mut Parser<'_>) -> Option<FontFaceRule> {
    let mut family: Option<String> = None;
    let mut sources: Vec<String> = Vec::new();
    let mut weight: Option<u16> = None;
    let mut italic = false;

    for item in RuleBodyParser::new(input, &mut FontFaceBodyParser) {
        let Ok(decl) = item else {
            continue;
        };
        match decl {
            FontFaceDecl::Family(v) => family = Some(v),
            FontFaceDecl::Src(mut v) => sources.append(&mut v),
            FontFaceDecl::Weight(v) => weight = Some(v),
            FontFaceDecl::StyleItalic(v) => italic = v,
            FontFaceDecl::Ignored => {}
        }
    }

    let family = family?;
    if sources.is_empty() {
        return None;
    }
    Some(FontFaceRule {
        family,
        sources,
        weight,
        italic,
    })
}

enum FontFaceDecl {
    Family(String),
    Src(Vec<String>),
    Weight(u16),
    StyleItalic(bool),
    /// A descriptor Nav does not use yet; it must not invalidate the rule.
    Ignored,
}

struct FontFaceBodyParser;

impl<'i> AtRuleParser<'i> for FontFaceBodyParser {
    type Prelude = ();
    type AtRule = FontFaceDecl;
    type Error = ();
}

impl<'i> QualifiedRuleParser<'i> for FontFaceBodyParser {
    type Prelude = ();
    type QualifiedRule = FontFaceDecl;
    type Error = ();
}

impl<'i> DeclarationParser<'i> for FontFaceBodyParser {
    type Declaration = FontFaceDecl;
    type Error = ();

    fn parse_value(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
        _start: &ParserState,
    ) -> Result<Self::Declaration, ParseError<()>> {
        let name = name.to_ascii_lowercase();
        match name.as_str() {
            "font-family" => parse_font_face_family(input).map(FontFaceDecl::Family),
            "src" => Ok(FontFaceDecl::Src(parse_font_face_src(input))),
            "font-weight" => parse_font_face_weight(input).map(FontFaceDecl::Weight),
            "font-style" => parse_font_face_style(input).map(FontFaceDecl::StyleItalic),
            // Real stylesheets emit descriptors such as `font-display`,
            // `font-stretch`, `size-adjust` and `unicode-range`. Skipping them
            // keeps the usable parts of the rule.
            _ => {
                while input.next().is_ok() {}
                Ok(FontFaceDecl::Ignored)
            }
        }
    }
}

impl<'i> RuleBodyItemParser<'i, FontFaceDecl, ()> for FontFaceBodyParser {
    fn parse_declarations(&self) -> bool {
        true
    }
    fn parse_qualified(&self) -> bool {
        false
    }
}

pub(super) fn parse_font_face_family(input: &mut Parser<'_>) -> Result<String, ParseError<()>> {
    if let Ok(s) = input.try_parse(|input| input.expect_string().map(|s| s.to_string())) {
        return Ok(s);
    }
    let ident = input.expect_ident()?.to_string();
    let mut name = ident;
    while let Ok(part) = input.try_parse(|input| input.expect_ident().map(|s| s.to_string())) {
        name.push(' ');
        name.push_str(&part);
    }
    Ok(name)
}

pub(super) fn parse_font_face_src(input: &mut Parser<'_>) -> Vec<String> {
    let mut out = Vec::new();
    loop {
        if let Ok(url) = input.try_parse(|input| {
            // An unquoted `url(...)` is tokenized as UnquotedUrl, while a
            // quoted one arrives as a function block. Google Fonts and most
            // generated stylesheets use the unquoted form.
            match input.next()? {
                Token::UnquotedUrl(value) => Ok(value.to_string()),
                Token::Function(name) if name.eq_ignore_ascii_case("url") => {
                    input.parse_nested_block(|input| {
                        if let Ok(s) =
                            input.try_parse(|input| input.expect_string().map(|s| s.to_string()))
                        {
                            return Ok(s);
                        }
                        // Unquoted URL: collect raw tokens.
                        let mut s = String::new();
                        while let Ok(token) = input.next_including_whitespace_and_comments() {
                            match token {
                                Token::WhiteSpace(_) | Token::Comment(_) => {}
                                Token::Ident(v) => s.push_str(v),
                                Token::QuotedString(v) => s.push_str(v),
                                Token::Number {
                                    int_value: Some(v), ..
                                } => s.push_str(&v.to_string()),
                                Token::Number { value, .. } => s.push_str(&value.to_string()),
                                Token::Delim(c) => s.push(*c),
                                Token::Colon => s.push(':'),
                                Token::Semicolon => s.push(';'),
                                Token::Comma => s.push(','),
                                Token::ParenthesisBlock
                                | Token::SquareBracketBlock
                                | Token::CurlyBracketBlock
                                | Token::Function(_)
                                | Token::BadUrl(_)
                                | Token::BadString(_)
                                | Token::CloseParenthesis
                                | Token::CloseSquareBracket
                                | Token::CloseCurlyBracket
                                | Token::Dimension { .. }
                                | Token::Percentage { .. } => {}
                                _ => {}
                            }
                        }
                        if s.is_empty() {
                            Err(ParseError::<()>::unexpected_token())
                        } else {
                            Ok(s)
                        }
                    })
                }
                _ => Err(ParseError::<()>::unexpected_token()),
            }
        }) {
            out.push(url);
            // consume optional format()/tech()
            while input
                .try_parse(|input| {
                    input.expect_function()?;
                    input.parse_nested_block(|input| {
                        while input.next().is_ok() {}
                        Ok::<_, ParseError<()>>(())
                    })
                })
                .is_ok()
            {}
        } else if input
            .try_parse(|input| input.expect_function_matching("local"))
            .is_ok()
        {
            let _ = input.parse_nested_block(|input| {
                while input.next().is_ok() {}
                Ok::<_, ParseError<()>>(())
            });
        } else if input.next().is_err() {
            break;
        }

        if input.try_parse(|input| input.expect_comma()).is_err() && input.is_exhausted() {
            break;
        }
    }
    out
}

pub(super) fn parse_font_face_weight(input: &mut Parser<'_>) -> Result<u16, ParseError<()>> {
    if let Ok(ident) = input.try_parse(|input| input.expect_ident_cloned()) {
        let name = ident.to_ascii_lowercase();
        return match name.as_str() {
            "normal" => Ok(400),
            "bold" => Ok(700),
            _ => Err(ParseError::unexpected_token()),
        };
    }
    let n = input.expect_number()?;
    if (1.0..=1000.0).contains(&n) {
        Ok(n.round() as u16)
    } else {
        Err(ParseError::unexpected_token())
    }
}

pub(super) fn parse_font_face_style(input: &mut Parser<'_>) -> Result<bool, ParseError<()>> {
    let ident = input.expect_ident()?.to_ascii_lowercase();
    match ident.as_str() {
        "normal" => Ok(false),
        "italic" | "oblique" => {
            let _ = input.try_parse(|input| input.expect_number().map(|_| ()));
            let _ = input.try_parse(|input| {
                let t = input.next()?;
                match t {
                    Token::Dimension { .. } => Ok(()),
                    _ => Err(ParseError::<()>::unexpected_token()),
                }
            });
            Ok(true)
        }
        _ => Err(ParseError::unexpected_token()),
    }
}
