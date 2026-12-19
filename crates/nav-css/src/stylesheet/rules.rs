// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use cssparser::{AtRuleParser, CowRcStr, ParseError, Parser, ParserState, QualifiedRuleParser};

use super::*;
use crate::selector::Selector;

#[derive(Default)]
pub(super) struct RuleParser {
    /// Media conditions inherited from enclosing `@media` blocks.
    pub(super) media: Vec<MediaCondition>,
    /// Collected top-level `@font-face` rules.
    pub(super) font_faces: Vec<FontFaceRule>,
}

#[derive(Clone, Debug)]
pub(super) enum AtRulePrelude {
    /// `@media` keeps its condition.
    Media(MediaCondition),
    /// `@supports` with an evaluated condition.
    Supports(bool),
    /// `@font-face` declaration block.
    FontFace,
    /// Other grouping rules are traversed; their contents are kept.
    Passthrough,
}

impl<'i> QualifiedRuleParser<'i> for RuleParser {
    type Prelude = Vec<Selector>;
    type QualifiedRule = Vec<StyleRule>;
    type Error = ();

    fn parse_prelude(&mut self, input: &mut Parser<'i>) -> Result<Self::Prelude, ParseError<()>> {
        Selector::parse_list(input)
    }

    fn parse_block(
        &mut self,
        selectors: Self::Prelude,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Self::QualifiedRule, ParseError<()>> {
        Ok(vec![StyleRule {
            selectors,
            declarations: parse_declaration_block(input),
            media: self.media.clone(),
        }])
    }
}

impl<'i> AtRuleParser<'i> for RuleParser {
    type Prelude = AtRulePrelude;
    type AtRule = Vec<StyleRule>;
    type Error = ();

    fn parse_prelude(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
    ) -> Result<Self::Prelude, ParseError<()>> {
        if name.eq_ignore_ascii_case("media") {
            return parse_media_condition(input).map(AtRulePrelude::Media);
        }
        if name.eq_ignore_ascii_case("supports") {
            let supported = parse_supports_condition(input).unwrap_or(false);
            return Ok(AtRulePrelude::Supports(supported));
        }
        if name.eq_ignore_ascii_case("font-face") {
            while input.next().is_ok() {}
            return Ok(AtRulePrelude::FontFace);
        }
        // Keep the contents of grouping rules we don't model yet (`@layer`,
        // `@container`, `@starting-style`, ...).
        while input.next().is_ok() {}
        let _ = name;
        Ok(AtRulePrelude::Passthrough)
    }

    fn parse_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Self::AtRule, ParseError<()>> {
        if matches!(prelude, AtRulePrelude::Supports(false)) {
            while input.next().is_ok() {}
            return Ok(Vec::new());
        }
        if matches!(prelude, AtRulePrelude::FontFace) {
            if let Some(face) = parse_font_face_block(input) {
                self.font_faces.push(face);
            }
            return Ok(Vec::new());
        }
        let mut nested = RuleParser {
            media: self.media.clone(),
            font_faces: Vec::new(),
        };
        if let AtRulePrelude::Media(condition) = prelude {
            nested.media.push(condition);
        }

        let mut parser = StyleSheetParser::new(input, &mut nested);
        let mut rules = Vec::new();
        for result in &mut parser {
            let Ok(mut found) = result else {
                continue;
            };
            rules.append(&mut found);
        }
        // Keep nested @font-face rules (rare, but harmless).
        self.font_faces.extend(nested.font_faces);
        Ok(rules)
    }

    fn rule_without_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
    ) -> Result<Self::AtRule, ()> {
        match prelude {
            // `@layer a, b;`, `@import ...;`-like statements: nothing to emit.
            AtRulePrelude::Passthrough => Ok(Vec::new()),
            AtRulePrelude::Media(_) | AtRulePrelude::Supports(_) | AtRulePrelude::FontFace => {
                Err(())
            }
        }
    }
}

pub(super) fn parse_supports_condition(input: &mut Parser<'_>) -> Result<bool, ParseError<()>> {
    parse_supports_or(input)
}

pub(super) fn parse_supports_or(input: &mut Parser<'_>) -> Result<bool, ParseError<()>> {
    let mut value = parse_supports_in_parens(input)?;
    let mut op: Option<String> = None;
    loop {
        let Ok(name) = input.try_parse(|input| input.expect_ident_cloned()) else {
            break;
        };
        let name = name.to_ascii_lowercase();
        if name != "and" && name != "or" {
            return Err(ParseError::unexpected_token());
        }
        if let Some(existing) = &op {
            if existing != &name {
                // Mixed and/or without parentheses is invalid.
                return Err(ParseError::unexpected_token());
            }
        } else {
            op = Some(name.clone());
        }
        let rhs = parse_supports_in_parens(input)?;
        value = match name.as_str() {
            "and" => value && rhs,
            "or" => value || rhs,
            _ => value,
        };
    }
    Ok(value)
}

pub(super) fn parse_supports_in_parens(input: &mut Parser<'_>) -> Result<bool, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("not"))
        .is_ok()
    {
        return Ok(!parse_supports_in_parens(input)?);
    }
    if input
        .try_parse(|input| input.expect_parenthesis_block())
        .is_ok()
    {
        return input.parse_nested_block(|input| {
            if let Ok(inner) = input.try_parse(parse_supports_condition) {
                input.expect_exhausted()?;
                return Ok(inner);
            }
            parse_supports_declaration(input)
        });
    }
    // General enclosed: supports(...) / unknown function.
    if input
        .try_parse(|input| input.expect_function().map(|_| ()))
        .is_ok()
    {
        return input.parse_nested_block(|input| {
            while input.next().is_ok() {}
            Ok(false)
        });
    }
    Err(ParseError::unexpected_token())
}

pub(super) fn parse_supports_declaration(input: &mut Parser<'_>) -> Result<bool, ParseError<()>> {
    let name = input.expect_ident()?.to_string();
    input.expect_colon()?;
    let start = input.position();
    while input.next().is_ok() {}
    let raw = input.slice_from(start).trim().to_owned();
    if raw.is_empty() {
        return Ok(false);
    }
    // Reuse normal declaration parsing. Rems/vars are not meaningful here; a
    // declaration that parses is considered supported.
    let mut value_parser = Parser::new(&raw);
    let Ok(declarations) = parse_declaration(&name, &mut value_parser) else {
        return Ok(false);
    };
    if value_parser.expect_exhausted().is_err() || declarations.is_empty() {
        return Ok(false);
    }
    Ok(true)
}
