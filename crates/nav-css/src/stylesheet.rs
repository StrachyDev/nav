// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fmt;
use std::sync::Arc;
use std::sync::OnceLock;

use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, StyleSheetParser, Token,
};
use nav_dom::{Document, HTML_NAMESPACE, Node, NodeData, NodeId};

use crate::selector::Selector;
use crate::style::{
    AlignItems, AlignSelf, BackgroundImage, BackgroundPosition, BackgroundRepeat, BackgroundSize,
    BorderColors, BorderRadius, BorderStyle, BorderStyles, BoxShadow, BoxSizing, CalcLength, Clear,
    Color, Content, ContentAtom, CounterChange, CounterStyle, CustomDeclaration, Declaration,
    Dimension, Display, Edges, FlexDirection, FlexWrap, FloatSide, FontSizeSpec, FontStyle,
    FontWeight, GradientDirection, GradientStop, GridAutoFlow, GridPlacement, JustifyContent,
    LetterSpacingSpec, LineHeightSpec, LinearGradient, MarginValue, Margins, MathOp, MaxHeight,
    MinHeight, ObjectFit, Overflow, OverflowWrap, Padding, Position, ScrollSnapAlign,
    ScrollSnapType, Side, TextAlign, TextDecoration, TextTransform, TrackBreadth, TrackSize,
    VerticalAlign, WhiteSpace, apply_math,
};

const USER_AGENT_CSS: &str = r#"
html, body, div, p, h1, h2, h3, h4, h5, h6,
ul, ol, li, dl, dt, dd, section, article, aside, header, footer, main, nav,
blockquote, pre, form, fieldset, hr, figure, figcaption, caption {
    display: block;
}

table {
    display: table;
}

thead {
    display: table-header-group;
}

tfoot {
    display: table-footer-group;
}

tbody {
    display: table-row-group;
}

tr {
    display: table-row;
}

td, th {
    display: table-cell;
    vertical-align: middle;
}

th {
    font-weight: bold;
    text-align: center;
}

head, title, meta, link, style, script, template, base, [hidden] {
    display: none;
}

span, a, strong, b, em, i, code, small, sub, sup, label, img {
    display: inline;
}

input, select, textarea, button {
    display: inline-block;
    font-size: 13px;
    line-height: normal;
}

input, select, textarea {
    background-color: #ffffff;
    color: #000000;
    border: 1px solid #767676;
    padding: 1px 3px;
}

input[type="hidden"] {
    display: none;
}

input[type="text"], input[type="search"], input[type="email"], input[type="url"],
input[type="tel"], input[type="password"], input[type="number"], input:not([type]) {
    width: 150px;
}

input[type="checkbox"], input[type="radio"] {
    width: 13px;
    height: 13px;
    padding: 0;
}

input[type="submit"], input[type="button"], input[type="reset"], button {
    background-color: #efefef;
    border: 1px solid #767676;
    padding: 1px 6px;
    text-align: center;
}

textarea {
    width: 300px;
    min-height: 60px;
    white-space: normal;
}

body { margin: 8px; }
h1 { font-size: 32px; font-weight: bold; margin: 21px 0; }
h2 { font-size: 24px; font-weight: bold; margin: 19px 0; }
h3 { font-size: 19px; font-weight: bold; margin: 18px 0; }
p { margin: 16px 0; }
ul, ol { margin: 16px 0; padding-left: 40px; }
strong, b { font-weight: bold; }
sup { vertical-align: super; }
sub { vertical-align: sub; }
pre, code, kbd, samp, tt { font-family: monospace; }
pre { white-space: pre; margin: 16px 0; }
"#;

/// Cascade origin of a stylesheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Origin {
    UserAgent,
    Author,
}

/// A media type understood by the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MediaType {
    All,
    Screen,
    Print,
    Unsupported,
}

/// A feature inside a media query.
#[derive(Clone, Copy, Debug, PartialEq)]
enum MediaFeature {
    MinWidth(f32),
    MaxWidth(f32),
    /// `(prefers-color-scheme: dark)` or `: light)`.
    PrefersColorScheme(bool),
}

impl MediaFeature {
    fn matches(self, viewport_width: f32, prefers_dark: bool) -> bool {
        match self {
            Self::MinWidth(min) => viewport_width >= min,
            Self::MaxWidth(max) => viewport_width <= max,
            Self::PrefersColorScheme(dark) => dark == prefers_dark,
        }
    }
}

/// One media query, such as `screen and (min-width: 600px)`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MediaQuery {
    /// `None` means the query does not restrict the media type.
    media_type: Option<MediaType>,
    features: Vec<MediaFeature>,
}

impl MediaQuery {
    fn matches(&self, viewport_width: f32, prefers_dark: bool) -> bool {
        let type_matches = match self.media_type.unwrap_or(MediaType::All) {
            MediaType::All | MediaType::Screen => true,
            MediaType::Print | MediaType::Unsupported => false,
        };
        type_matches
            && self
                .features
                .iter()
                .all(|feature| feature.matches(viewport_width, prefers_dark))
    }
}

/// A comma-separated media query list. An empty list is unconditional.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MediaCondition {
    queries: Vec<MediaQuery>,
}

impl MediaCondition {
    pub(crate) fn matches(&self, viewport_width: f32, prefers_dark: bool) -> bool {
        self.queries.is_empty()
            || self
                .queries
                .iter()
                .any(|query| query.matches(viewport_width, prefers_dark))
    }
}

/// A parsed CSS stylesheet.
///
/// This is the parser representation, not the runtime one: [`StyleProgram`]
/// flattens its rules into compact arenas and owns the source text.
///
/// [`StyleProgram`]: crate::StyleProgram
/// A parsed `@font-face` rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFaceRule {
    pub family: String,
    pub sources: Vec<String>,
    pub weight: Option<u16>,
    pub italic: bool,
}

pub struct StyleSheet {
    pub(crate) origin: Origin,
    pub(crate) rules: Vec<StyleRule>,
    pub(crate) font_faces: Vec<FontFaceRule>,
    pub(crate) source: Arc<str>,
}

impl fmt::Debug for StyleSheet {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("StyleSheet")
            .field("origin", &self.origin)
            .field("rules", &self.rules)
            .field("font_faces", &self.font_faces)
            .field("source_len", &self.source.len())
            .finish()
    }
}

impl StyleSheet {
    /// Parses an author stylesheet. Invalid rules and declarations are skipped.
    pub fn parse(css: &str) -> Self {
        Self::parse_with_origin(css, Origin::Author)
    }

    /// Parses an author stylesheet, taking ownership of its source text.
    pub fn parse_owned(css: String) -> Self {
        Self::parse_owned_with_origin(css, Origin::Author)
    }

    /// Parsed `@font-face` rules.
    pub fn font_faces(&self) -> &[FontFaceRule] {
        &self.font_faces
    }

    fn parse_with_origin(css: &str, origin: Origin) -> Self {
        let (rules, font_faces) = parse_rules(css);
        Self {
            origin,
            rules,
            font_faces,
            source: Arc::from(css),
        }
    }

    fn parse_owned_with_origin(css: String, origin: Origin) -> Self {
        let (rules, font_faces) = parse_rules(&css);
        Self {
            origin,
            rules,
            font_faces,
            source: Arc::from(css),
        }
    }

    /// Returns the source text this stylesheet was parsed from.
    pub fn source(&self) -> &str {
        &self.source
    }
}

fn parse_rules(css: &str) -> (Vec<StyleRule>, Vec<FontFaceRule>) {
    let mut parser = Parser::new(css);
    let mut rule_parser = RuleParser::default();
    let mut rules = Vec::new();

    for result in StyleSheetParser::new(&mut parser, &mut rule_parser) {
        let Ok(mut found) = result else {
            continue;
        };
        rules.append(&mut found);
    }
    rules.retain(|rule| !rule.declarations.is_empty());
    (rules, rule_parser.font_faces)
}

/// Returns the shared user-agent stylesheet.
pub(crate) fn user_agent_stylesheet() -> &'static StyleSheet {
    static STYLESHEET: OnceLock<StyleSheet> = OnceLock::new();
    STYLESHEET.get_or_init(|| StyleSheet::parse_with_origin(USER_AGENT_CSS, Origin::UserAgent))
}

/// Where an author stylesheet comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StyleSource {
    /// The contents of an inline `<style>` element.
    Inline { css: String },
    /// A `<link rel="stylesheet">` reference, resolved by the caller.
    External { href: String },
}

/// Extracts author stylesheet sources in document order.
pub fn style_sources_from_document(document: &Document) -> Vec<StyleSource> {
    let mut sources = Vec::new();
    collect_style_sources(document, document.root(), &mut sources);
    sources
}

/// Extracts and concatenates the text of every HTML `<style>` element.
pub fn stylesheets_from_document(document: &Document) -> Vec<StyleSheet> {
    let mut css = String::new();
    for source in style_sources_from_document(document) {
        if let StyleSource::Inline { css: text } = source {
            css.push_str(&text);
            css.push('\n');
        }
    }

    if css.trim().is_empty() {
        Vec::new()
    } else {
        vec![StyleSheet::parse(&css)]
    }
}

fn collect_style_sources(document: &Document, node: NodeId, sources: &mut Vec<StyleSource>) {
    if let Some(NodeData::Element(element)) = document.node(node).map(Node::data)
        && element.namespace() == HTML_NAMESPACE
    {
        if element.name().eq_ignore_ascii_case("style") {
            let mut css = String::new();
            collect_text(document, node, &mut css);
            if !css.trim().is_empty() {
                sources.push(StyleSource::Inline { css });
            }
            return;
        }
        if element.name().eq_ignore_ascii_case("link") {
            if let Some(href) = stylesheet_link_href(element) {
                sources.push(StyleSource::External { href });
            }
            return;
        }
    }

    for child in document.children(node) {
        collect_style_sources(document, child, sources);
    }
}

fn stylesheet_link_href(element: &nav_dom::Element) -> Option<String> {
    if element.attribute("disabled").is_some() {
        return None;
    }
    let rel = element.attribute("rel")?;
    if rel
        .split_ascii_whitespace()
        .any(|token| token.eq_ignore_ascii_case("alternate"))
    {
        return None;
    }
    if !rel
        .split_ascii_whitespace()
        .any(|token| token.eq_ignore_ascii_case("stylesheet"))
    {
        return None;
    }
    if let Some(media) = element.attribute("media") {
        let media = media.trim();
        if !media.is_empty() && !media.eq_ignore_ascii_case("all") {
            return None;
        }
    }
    let href = element.attribute("href")?.trim();
    if href.is_empty() {
        return None;
    }
    Some(href.to_owned())
}

fn collect_text(document: &Document, node: NodeId, output: &mut String) {
    if let Some(NodeData::Text(text)) = document.node(node).map(Node::data) {
        output.push_str(text);
        return;
    }

    for child in document.children(node) {
        collect_text(document, child, output);
    }
}

#[derive(Clone, Debug)]
pub(crate) struct StyleRule {
    pub(crate) selectors: Vec<Selector>,
    pub(crate) declarations: Vec<ParsedDeclaration>,
    /// Conditions from enclosing `@media` rules; all must match.
    pub(crate) media: Vec<MediaCondition>,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedDeclaration {
    pub(crate) declaration: Declaration,
    pub(crate) important: bool,
}

/// Parses a `style` attribute into declarations.
pub(crate) fn parse_style_attribute(text: &str) -> Vec<ParsedDeclaration> {
    let mut parser = Parser::new(text);
    parse_declaration_block(&mut parser)
}

fn parse_declaration_block(input: &mut Parser<'_>) -> Vec<ParsedDeclaration> {
    let mut declaration_parser = DeclarationBlockParser;
    let mut declarations = Vec::new();

    for result in RuleBodyParser::new(input, &mut declaration_parser) {
        let Ok(mut found) = result else {
            continue;
        };
        declarations.append(&mut found);
    }

    declarations
}

#[derive(Default)]
struct RuleParser {
    /// Media conditions inherited from enclosing `@media` blocks.
    media: Vec<MediaCondition>,
    /// Collected top-level `@font-face` rules.
    font_faces: Vec<FontFaceRule>,
}

#[derive(Clone, Debug)]
enum AtRulePrelude {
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

fn parse_supports_condition(input: &mut Parser<'_>) -> Result<bool, ParseError<()>> {
    parse_supports_or(input)
}

fn parse_supports_or(input: &mut Parser<'_>) -> Result<bool, ParseError<()>> {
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

fn parse_supports_in_parens(input: &mut Parser<'_>) -> Result<bool, ParseError<()>> {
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

fn parse_supports_declaration(input: &mut Parser<'_>) -> Result<bool, ParseError<()>> {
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

fn parse_font_face_block(input: &mut Parser<'_>) -> Option<FontFaceRule> {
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

fn parse_font_face_family(input: &mut Parser<'_>) -> Result<String, ParseError<()>> {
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

fn parse_font_face_src(input: &mut Parser<'_>) -> Vec<String> {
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

fn parse_font_face_weight(input: &mut Parser<'_>) -> Result<u16, ParseError<()>> {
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

fn parse_font_face_style(input: &mut Parser<'_>) -> Result<bool, ParseError<()>> {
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

fn parse_media_condition(input: &mut Parser<'_>) -> Result<MediaCondition, ParseError<()>> {
    let queries = input.parse_comma_separated(parse_media_query)?;
    Ok(MediaCondition { queries })
}

fn parse_media_query(input: &mut Parser<'_>) -> Result<MediaQuery, ParseError<()>> {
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

fn parse_media_type(name: &str) -> MediaType {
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

fn parse_media_feature_block(input: &mut Parser<'_>) -> Result<MediaFeature, ParseError<()>> {
    match input.next()? {
        Token::ParenthesisBlock => input.parse_nested_block(parse_media_feature),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_media_feature(input: &mut Parser<'_>) -> Result<MediaFeature, ParseError<()>> {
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

struct DeclarationBlockParser;

impl<'i> DeclarationParser<'i> for DeclarationBlockParser {
    type Declaration = Vec<ParsedDeclaration>;
    type Error = ();

    fn parse_value(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
        _start: &ParserState,
    ) -> Result<Self::Declaration, ParseError<()>> {
        // Consume the value once to recover its raw source text. Custom
        // properties and `var()` references need the text as authored.
        let start = input.position();
        while input.next().is_ok() {}
        let raw = input.slice_from(start);
        input.expect_exhausted()?;
        let (value, important) = split_important(raw);

        if name.starts_with("--") {
            return Ok(vec![ParsedDeclaration {
                declaration: Declaration::Custom(Box::new(CustomDeclaration {
                    name: Arc::from(name.as_ref()),
                    value: Arc::from(value),
                })),
                important,
            }]);
        }

        // Font size and line height resolve `rem` during style computation,
        // where the root element's own font size is known. Other properties
        // are deferred so their `rem` units can be resolved against the final
        // root size.
        let relative_font =
            name.eq_ignore_ascii_case("font-size") || name.eq_ignore_ascii_case("line-height");
        if contains_var_function(&value) || (!relative_font && contains_rem_unit(&value)) {
            return Ok(vec![ParsedDeclaration {
                declaration: Declaration::Pending(Box::new(CustomDeclaration {
                    name: Arc::from(name.as_ref()),
                    value: Arc::from(value),
                })),
                important,
            }]);
        }

        let mut value_parser = Parser::new(&value);
        let declarations = parse_declaration(&name, &mut value_parser)?;
        value_parser.expect_exhausted()?;

        Ok(declarations
            .into_iter()
            .map(|declaration| ParsedDeclaration {
                declaration,
                important,
            })
            .collect())
    }
}

impl<'i> QualifiedRuleParser<'i> for DeclarationBlockParser {
    type Prelude = ();
    type QualifiedRule = Vec<ParsedDeclaration>;
    type Error = ();
}

impl<'i> AtRuleParser<'i> for DeclarationBlockParser {
    type Prelude = ();
    type AtRule = Vec<ParsedDeclaration>;
    type Error = ();
}

impl<'i> RuleBodyItemParser<'i, Vec<ParsedDeclaration>, ()> for DeclarationBlockParser {
    fn parse_declarations(&self) -> bool {
        true
    }

    fn parse_qualified(&self) -> bool {
        false
    }
}

/// Parses a substituted declaration value for a known property.
///
/// `rem` units are resolved against the computed root font size before
/// parsing, so relative lengths that arrive through `var()` substitution or
/// `calc()` use the document's real root size.
pub(crate) fn parse_declaration_value(
    name: &str,
    value: &str,
    root_font_size: f32,
) -> Vec<Declaration> {
    let resolved = contains_rem_unit(value).then(|| resolve_rem_units(value, root_font_size));
    let mut input = Parser::new(resolved.as_deref().unwrap_or(value));
    let declarations = parse_declaration(name, &mut input).unwrap_or_default();
    if input.expect_exhausted().is_ok() {
        declarations
    } else {
        Vec::new()
    }
}

fn contains_var_function(value: &str) -> bool {
    value
        .as_bytes()
        .windows(4)
        .any(|window| window.eq_ignore_ascii_case(b"var("))
}

/// Returns whether `value` contains a `rem` unit outside quoted strings.
fn contains_rem_unit(value: &str) -> bool {
    rem_unit_ranges(value).next().is_some()
}

/// Replaces CSS `rem` units with pixels.
fn resolve_rem_units(value: &str, root_font_size: f32) -> String {
    let mut output = String::with_capacity(value.len());
    let mut copied = 0;
    for range in rem_unit_ranges(value) {
        output.push_str(&value[copied..range.start]);
        let number = value[range.number.clone()]
            .trim()
            .parse::<f32>()
            .unwrap_or(0.0);
        let px = number * root_font_size;
        if px == 0.0 {
            output.push_str("0px");
        } else {
            output.push_str(&format!("{px}px"));
        }
        copied = range.end;
    }
    output.push_str(&value[copied..]);
    output
}

#[derive(Clone, Debug)]
struct RemUnitRange {
    /// Byte range of the number, including an optional sign.
    number: std::ops::Range<usize>,
    /// Byte range of the whole number and `rem` unit.
    start: usize,
    end: usize,
}

/// Locates `rem` units in a declaration value, ignoring quoted strings.
///
/// This is intentionally a small scanner rather than a full tokenizer: the
/// values reaching it are already restricted to lengths and `calc()`.
fn rem_unit_ranges(value: &str) -> RemUnitRanges<'_> {
    RemUnitRanges {
        value,
        index: 0,
        quote: None,
        done: false,
    }
}

struct RemUnitRanges<'a> {
    value: &'a str,
    index: usize,
    quote: Option<u8>,
    done: bool,
}

impl Iterator for RemUnitRanges<'_> {
    type Item = RemUnitRange;

    fn next(&mut self) -> Option<RemUnitRange> {
        if self.done {
            return None;
        }
        let bytes = self.value.as_bytes();
        while self.index < bytes.len() {
            let byte = bytes[self.index];
            if let Some(active) = self.quote {
                if byte == b'\\' {
                    self.index += 2;
                    continue;
                }
                if byte == active {
                    self.quote = None;
                }
                self.index += 1;
                continue;
            }
            if byte == b'"' || byte == b'\'' {
                self.quote = Some(byte);
                self.index += 1;
                continue;
            }
            if !is_number_start(bytes, self.index) {
                self.index += 1;
                continue;
            }

            let start = self.index;
            let mut cursor = self.index;
            if bytes[cursor] == b'+' || bytes[cursor] == b'-' {
                cursor += 1;
            }
            let number_start = cursor;
            let mut has_digit = false;
            while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                has_digit = true;
                cursor += 1;
            }
            if cursor < bytes.len() && bytes[cursor] == b'.' {
                cursor += 1;
                while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                    has_digit = true;
                    cursor += 1;
                }
            }
            if !has_digit {
                self.index += 1;
                continue;
            }
            if cursor < bytes.len() && (bytes[cursor] == b'e' || bytes[cursor] == b'E') {
                let mut exponent = cursor + 1;
                if exponent < bytes.len() && (bytes[exponent] == b'+' || bytes[exponent] == b'-') {
                    exponent += 1;
                }
                let mut has_exponent = false;
                while exponent < bytes.len() && bytes[exponent].is_ascii_digit() {
                    has_exponent = true;
                    exponent += 1;
                }
                if has_exponent {
                    cursor = exponent;
                }
            }
            if cursor + 3 > bytes.len() || !bytes[cursor..cursor + 3].eq_ignore_ascii_case(b"rem") {
                self.index += 1;
                continue;
            }
            let end = cursor + 3;
            if bytes
                .get(end)
                .is_some_and(|next| next.is_ascii_alphanumeric() || *next == b'_' || *next == b'-')
            {
                self.index += 1;
                continue;
            }
            self.index = end;
            return Some(RemUnitRange {
                number: number_start..cursor,
                start,
                end,
            });
        }
        self.done = true;
        None
    }
}

fn is_number_start(bytes: &[u8], index: usize) -> bool {
    let byte = bytes[index];
    let starts_number = byte.is_ascii_digit()
        || byte == b'.'
        || ((byte == b'+' || byte == b'-')
            && bytes
                .get(index + 1)
                .is_some_and(|next| next.is_ascii_digit() || *next == b'.'));
    if !starts_number {
        return false;
    }
    match index.checked_sub(1).map(|previous| bytes[previous]) {
        Some(previous) => {
            !(previous.is_ascii_alphanumeric() || previous == b'_' || previous == b'-')
        }
        None => true,
    }
}

fn split_important(raw: &str) -> (String, bool) {
    let trimmed = raw.trim();
    if let Some(index) = last_unquoted_bang(trimmed)
        && trimmed[index + 1..]
            .trim()
            .eq_ignore_ascii_case("important")
    {
        return (trimmed[..index].trim_end().to_owned(), true);
    }
    (trimmed.to_owned(), false)
}

/// Returns the index of the last `!` that is not inside a string literal.
fn last_unquoted_bang(value: &str) -> Option<usize> {
    let mut quote = None;
    let mut found = None;
    let mut index = 0;
    let bytes = value.as_bytes();
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(active) = quote {
            if byte == b'\\' {
                index += 1;
            } else if byte == active {
                quote = None;
            }
        } else {
            match byte {
                b'"' | b'\'' => quote = Some(byte),
                b'!' => found = Some(index),
                b'\\' => index += 1,
                _ => {}
            }
        }
        index += 1;
    }
    found
}

fn parse_declaration(
    name: &str,
    input: &mut Parser<'_>,
) -> Result<Vec<Declaration>, ParseError<()>> {
    let declaration = if name.eq_ignore_ascii_case("display") {
        vec![Declaration::Display(parse_display(input)?)]
    } else if name.eq_ignore_ascii_case("position") {
        vec![Declaration::Position(parse_position(input)?)]
    } else if name.eq_ignore_ascii_case("float") {
        vec![Declaration::Float(parse_float(input)?)]
    } else if name.eq_ignore_ascii_case("clear") {
        vec![Declaration::Clear(parse_clear(input)?)]
    } else if name.eq_ignore_ascii_case("inset") {
        let (top, right, bottom, left) = parse_inset_edges(input)?;
        vec![
            Declaration::Top(top),
            Declaration::Right(right),
            Declaration::Bottom(bottom),
            Declaration::Left(left),
        ]
    } else if name.eq_ignore_ascii_case("top") {
        vec![Declaration::Top(parse_dimension(input)?)]
    } else if name.eq_ignore_ascii_case("right") {
        vec![Declaration::Right(parse_dimension(input)?)]
    } else if name.eq_ignore_ascii_case("bottom") {
        vec![Declaration::Bottom(parse_dimension(input)?)]
    } else if name.eq_ignore_ascii_case("left") {
        vec![Declaration::Left(parse_dimension(input)?)]
    } else if name.eq_ignore_ascii_case("color") {
        vec![Declaration::Color(parse_color(input)?)]
    } else if name.eq_ignore_ascii_case("background-color") {
        vec![Declaration::BackgroundColor(parse_color(input)?)]
    } else if name.eq_ignore_ascii_case("background-image") {
        vec![Declaration::BackgroundImage(parse_background_image(input)?)]
    } else if name.eq_ignore_ascii_case("background-size") {
        vec![Declaration::BackgroundSize(parse_background_size(input)?)]
    } else if name.eq_ignore_ascii_case("background-position") {
        vec![Declaration::BackgroundPosition(parse_background_position(
            input,
        )?)]
    } else if name.eq_ignore_ascii_case("background-repeat") {
        vec![Declaration::BackgroundRepeat(parse_background_repeat(
            input,
        )?)]
    } else if name.eq_ignore_ascii_case("mask-image")
        || name.eq_ignore_ascii_case("-webkit-mask-image")
    {
        vec![Declaration::MaskImage(parse_background_image(input)?)]
    } else if name.eq_ignore_ascii_case("mask-size")
        || name.eq_ignore_ascii_case("-webkit-mask-size")
    {
        vec![Declaration::MaskSize(parse_background_size(input)?)]
    } else if name.eq_ignore_ascii_case("mask-position")
        || name.eq_ignore_ascii_case("-webkit-mask-position")
    {
        vec![Declaration::MaskPosition(parse_background_position(input)?)]
    } else if name.eq_ignore_ascii_case("mask-repeat")
        || name.eq_ignore_ascii_case("-webkit-mask-repeat")
    {
        vec![Declaration::MaskRepeat(parse_background_repeat(input)?)]
    } else if name.eq_ignore_ascii_case("background") {
        parse_background_shorthand(input)?
    } else if name.eq_ignore_ascii_case("font-size") {
        vec![Declaration::FontSize(parse_font_size(input)?)]
    } else if name.eq_ignore_ascii_case("font-weight") {
        vec![Declaration::FontWeight(parse_font_weight(input)?)]
    } else if name.eq_ignore_ascii_case("font-style") {
        vec![Declaration::FontStyle(parse_font_style(input)?)]
    } else if name.eq_ignore_ascii_case("font-family") {
        vec![Declaration::FontFamily(parse_font_family(input)?)]
    } else if name.eq_ignore_ascii_case("line-height") {
        vec![Declaration::LineHeight(parse_line_height(input)?)]
    } else if name.eq_ignore_ascii_case("-webkit-line-clamp")
        || name.eq_ignore_ascii_case("line-clamp")
    {
        vec![Declaration::LineClamp(parse_line_clamp(input)?)]
    } else if name.eq_ignore_ascii_case("letter-spacing") {
        vec![Declaration::LetterSpacing(parse_letter_spacing(input)?)]
    } else if name.eq_ignore_ascii_case("word-spacing") {
        vec![Declaration::WordSpacing(parse_word_spacing(input)?)]
    } else if name.eq_ignore_ascii_case("text-transform") {
        vec![Declaration::TextTransform(parse_text_transform(input)?)]
    } else if name.eq_ignore_ascii_case("text-decoration") {
        vec![Declaration::TextDecoration(parse_text_decoration(input)?)]
    } else if name.eq_ignore_ascii_case("text-decoration-line") {
        vec![Declaration::TextDecoration(parse_text_decoration_line(
            input,
        )?)]
    } else if name.eq_ignore_ascii_case("width") {
        vec![Declaration::Width(parse_dimension(input)?)]
    } else if name.eq_ignore_ascii_case("height") {
        vec![Declaration::Height(parse_dimension(input)?)]
    } else if name.eq_ignore_ascii_case("min-width") {
        vec![Declaration::MinWidth(parse_non_negative_dimension(input)?)]
    } else if name.eq_ignore_ascii_case("max-width") {
        vec![Declaration::MaxWidth(parse_max_width(input)?)]
    } else if name.eq_ignore_ascii_case("max-height") {
        vec![Declaration::MaxHeight(parse_max_height(input)?)]
    } else if name.eq_ignore_ascii_case("min-height") {
        vec![Declaration::MinHeight(parse_min_height(input)?)]
    } else if name.eq_ignore_ascii_case("grid-template") {
        parse_grid_template_shorthand(input)?
    } else if name.eq_ignore_ascii_case("grid-template-columns") {
        vec![Declaration::GridTemplateColumns(parse_grid_template(
            input,
        )?)]
    } else if name.eq_ignore_ascii_case("grid-template-rows") {
        vec![Declaration::GridTemplateRows(parse_grid_template(input)?)]
    } else if name.eq_ignore_ascii_case("grid-column") {
        vec![Declaration::GridColumn(parse_grid_placement(input)?)]
    } else if name.eq_ignore_ascii_case("grid-template-areas") {
        vec![Declaration::GridTemplateAreas(parse_grid_template_areas(
            input,
        )?)]
    } else if name.eq_ignore_ascii_case("grid-auto-flow") {
        vec![Declaration::GridAutoFlow(parse_grid_auto_flow(input)?)]
    } else if name.eq_ignore_ascii_case("grid-row") {
        vec![Declaration::GridRow(parse_grid_placement(input)?)]
    } else if name.eq_ignore_ascii_case("grid-area") {
        parse_grid_area_declarations(input)?
    } else if name.eq_ignore_ascii_case("margin") {
        vec![Declaration::Margin(parse_margins(input)?)]
    } else if name.eq_ignore_ascii_case("margin-top") {
        vec![Declaration::MarginTop(parse_margin_value(input)?)]
    } else if name.eq_ignore_ascii_case("margin-right") {
        vec![Declaration::MarginRight(parse_margin_value(input)?)]
    } else if name.eq_ignore_ascii_case("margin-bottom") {
        vec![Declaration::MarginBottom(parse_margin_value(input)?)]
    } else if name.eq_ignore_ascii_case("margin-left") {
        vec![Declaration::MarginLeft(parse_margin_value(input)?)]
    } else if name.eq_ignore_ascii_case("padding") {
        vec![Declaration::Padding(Box::new(parse_padding_edges(input)?))]
    } else if name.eq_ignore_ascii_case("padding-top") {
        vec![Declaration::PaddingTop(parse_padding_value(input)?)]
    } else if name.eq_ignore_ascii_case("padding-right") {
        vec![Declaration::PaddingRight(parse_padding_value(input)?)]
    } else if name.eq_ignore_ascii_case("padding-bottom") {
        vec![Declaration::PaddingBottom(parse_padding_value(input)?)]
    } else if name.eq_ignore_ascii_case("padding-left") {
        vec![Declaration::PaddingLeft(parse_padding_value(input)?)]
    } else if let Some(declaration) = parse_border_side_declaration(name, input)? {
        declaration
    } else if name.eq_ignore_ascii_case("border") {
        vec![parse_border(input)?]
    } else if name.eq_ignore_ascii_case("border-width") {
        vec![Declaration::BorderWidth(parse_border_widths(input)?)]
    } else if name.eq_ignore_ascii_case("border-style") {
        vec![Declaration::BorderStyle(parse_border_styles(input)?)]
    } else if name.eq_ignore_ascii_case("border-color") {
        vec![Declaration::BorderColor(parse_border_colors(input)?)]
    } else if name.eq_ignore_ascii_case("border-radius") {
        vec![Declaration::BorderRadius(parse_border_radius(input)?)]
    } else if name.eq_ignore_ascii_case("outline") {
        vec![parse_outline(input)?]
    } else if name.eq_ignore_ascii_case("outline-offset") {
        vec![Declaration::OutlineOffset(parse_length(input)?)]
    } else if name.eq_ignore_ascii_case("overflow") {
        let first = parse_overflow(input)?;
        let second = input.try_parse(parse_overflow).ok();
        if let Some(y) = second {
            // Two-value form: overflow: <overflow-x> <overflow-y>
            vec![Declaration::OverflowX(first), Declaration::OverflowY(y)]
        } else {
            vec![Declaration::Overflow(first)]
        }
    } else if name.eq_ignore_ascii_case("overflow-x") {
        vec![Declaration::OverflowX(parse_overflow(input)?)]
    } else if name.eq_ignore_ascii_case("overflow-y") {
        vec![Declaration::OverflowY(parse_overflow(input)?)]
    } else if name.eq_ignore_ascii_case("scroll-snap-type") {
        vec![Declaration::ScrollSnapType(parse_scroll_snap_type(input)?)]
    } else if name.eq_ignore_ascii_case("scroll-snap-align") {
        vec![Declaration::ScrollSnapAlign(parse_scroll_snap_align(
            input,
        )?)]
    } else if name.eq_ignore_ascii_case("text-align") {
        vec![Declaration::TextAlign(parse_text_align(input)?)]
    } else if name.eq_ignore_ascii_case("text-indent") {
        vec![Declaration::TextIndent(parse_dimension(input)?)]
    } else if name.eq_ignore_ascii_case("box-sizing") {
        vec![Declaration::BoxSizing(parse_box_sizing(input)?)]
    } else if name.eq_ignore_ascii_case("white-space") {
        vec![Declaration::WhiteSpace(parse_white_space(input)?)]
    } else if name.eq_ignore_ascii_case("overflow-wrap") || name.eq_ignore_ascii_case("word-wrap") {
        vec![Declaration::OverflowWrap(parse_overflow_wrap(input)?)]
    } else if name.eq_ignore_ascii_case("word-break") {
        if let Some(value) = parse_word_break(input)? {
            vec![Declaration::OverflowWrap(value)]
        } else {
            return Ok(Vec::new());
        }
    } else if name.eq_ignore_ascii_case("vertical-align") {
        vec![Declaration::VerticalAlign(parse_vertical_align(input)?)]
    } else if name.eq_ignore_ascii_case("flex-direction") {
        vec![Declaration::FlexDirection(parse_flex_direction(input)?)]
    } else if name.eq_ignore_ascii_case("flex-wrap") {
        vec![Declaration::FlexWrap(parse_flex_wrap(input)?)]
    } else if name.eq_ignore_ascii_case("flex-grow") {
        vec![Declaration::FlexGrow(parse_flex_factor(input)?)]
    } else if name.eq_ignore_ascii_case("flex-shrink") {
        vec![Declaration::FlexShrink(parse_flex_factor(input)?)]
    } else if name.eq_ignore_ascii_case("flex-basis") {
        vec![Declaration::FlexBasis(parse_flex_basis(input)?)]
    } else if name.eq_ignore_ascii_case("flex") {
        let (grow, shrink, basis) = parse_flex(input)?;
        vec![
            Declaration::FlexGrow(grow),
            Declaration::FlexShrink(shrink),
            Declaration::FlexBasis(basis),
        ]
    } else if name.eq_ignore_ascii_case("gap") {
        let (row, column) = parse_gap(input)?;
        vec![Declaration::RowGap(row), Declaration::ColumnGap(column)]
    } else if name.eq_ignore_ascii_case("row-gap") {
        vec![Declaration::RowGap(parse_gap_length(input)?)]
    } else if name.eq_ignore_ascii_case("column-gap") {
        vec![Declaration::ColumnGap(parse_gap_length(input)?)]
    } else if name.eq_ignore_ascii_case("justify-content") {
        vec![Declaration::JustifyContent(parse_justify_content(input)?)]
    } else if name.eq_ignore_ascii_case("align-items") {
        vec![Declaration::AlignItems(parse_align_items(input)?)]
    } else if name.eq_ignore_ascii_case("align-self") {
        vec![Declaration::AlignSelf(parse_align_self(input)?)]
    } else if name.eq_ignore_ascii_case("content") {
        vec![Declaration::Content(parse_content(input)?)]
    } else if name.eq_ignore_ascii_case("counter-reset") {
        vec![Declaration::CounterReset(parse_counter_changes(input, 0)?)]
    } else if name.eq_ignore_ascii_case("counter-increment") {
        vec![Declaration::CounterIncrement(parse_counter_changes(
            input, 1,
        )?)]
    } else if name.eq_ignore_ascii_case("justify-items") {
        vec![Declaration::JustifyItems(parse_justify_items(input)?)]
    } else if name.eq_ignore_ascii_case("justify-self") {
        vec![Declaration::JustifySelf(parse_justify_self(input)?)]
    } else if name.eq_ignore_ascii_case("order") {
        vec![Declaration::Order(parse_integer(input)?)]
    } else if name.eq_ignore_ascii_case("opacity") {
        let value = match input.next()? {
            Token::Number { value, .. } => *value,
            Token::Percentage { unit_value, .. } => *unit_value,
            _ => return Err(ParseError::unexpected_token()),
        };
        vec![Declaration::Opacity(value.clamp(0.0, 1.0))]
    } else if name.eq_ignore_ascii_case("visibility") {
        let value = input.expect_ident()?.to_ascii_lowercase();
        let visibility = match value.as_str() {
            "hidden" | "collapse" => crate::style::Visibility::Hidden,
            "visible" => crate::style::Visibility::Visible,
            _ => return Err(ParseError::unexpected_token()),
        };
        vec![Declaration::Visibility(visibility)]
    } else if name.eq_ignore_ascii_case("pointer-events") {
        let value = input.expect_ident()?.to_ascii_lowercase();
        let pointer_events = match value.as_str() {
            "none" => crate::style::PointerEvents::None,
            "auto" => crate::style::PointerEvents::Auto,
            _ => return Err(ParseError::unexpected_token()),
        };
        vec![Declaration::PointerEvents(pointer_events)]
    } else if name.eq_ignore_ascii_case("z-index") {
        let value = if input
            .try_parse(|input| input.expect_ident_matching("auto"))
            .is_ok()
        {
            None
        } else {
            Some(parse_integer(input)?)
        };
        vec![Declaration::ZIndex(value)]
    } else if name.eq_ignore_ascii_case("object-fit") {
        vec![Declaration::ObjectFit(parse_object_fit(input)?)]
    } else if name.eq_ignore_ascii_case("object-position") {
        vec![Declaration::ObjectPosition(parse_background_position(
            input,
        )?)]
    } else if name.eq_ignore_ascii_case("aspect-ratio") {
        vec![Declaration::AspectRatio(parse_aspect_ratio(input)?)]
    } else if name.eq_ignore_ascii_case("box-shadow") {
        vec![Declaration::BoxShadow(parse_box_shadow(input)?)]
    } else {
        while input.next().is_ok() {}
        return Ok(Vec::new());
    };

    Ok(declaration)
}

fn parse_position(input: &mut Parser<'_>) -> Result<Position, ParseError<()>> {
    let value = input.expect_ident()?.to_ascii_lowercase();
    match value.as_str() {
        "static" => Ok(Position::Static),
        "relative" => Ok(Position::Relative),
        "absolute" => Ok(Position::Absolute),
        "fixed" => Ok(Position::Fixed),
        "sticky" => Ok(Position::Sticky),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_float(input: &mut Parser<'_>) -> Result<FloatSide, ParseError<()>> {
    match input.expect_ident()?.to_ascii_lowercase().as_str() {
        "none" => Ok(FloatSide::None),
        "left" => Ok(FloatSide::Left),
        "right" => Ok(FloatSide::Right),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_clear(input: &mut Parser<'_>) -> Result<Clear, ParseError<()>> {
    match input.expect_ident()?.to_ascii_lowercase().as_str() {
        "none" => Ok(Clear::None),
        "left" => Ok(Clear::Left),
        "right" => Ok(Clear::Right),
        "both" => Ok(Clear::Both),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_display(input: &mut Parser<'_>) -> Result<Display, ParseError<()>> {
    let value = input.expect_ident()?;
    if value.eq_ignore_ascii_case("none") {
        Ok(Display::None)
    } else if value.eq_ignore_ascii_case("block") {
        Ok(Display::Block)
    } else if value.eq_ignore_ascii_case("inline") {
        Ok(Display::Inline)
    } else if value.eq_ignore_ascii_case("contents") {
        Ok(Display::Contents)
    } else if value.eq_ignore_ascii_case("inline-block") {
        Ok(Display::InlineBlock)
    } else if value.eq_ignore_ascii_case("inline-flex") {
        Ok(Display::InlineFlex)
    } else if value.eq_ignore_ascii_case("inline-grid") {
        Ok(Display::InlineGrid)
    } else if value.eq_ignore_ascii_case("table") {
        Ok(Display::Table)
    } else if value.eq_ignore_ascii_case("inline-table") {
        Ok(Display::InlineTable)
    } else if value.eq_ignore_ascii_case("table-row") {
        Ok(Display::TableRow)
    } else if value.eq_ignore_ascii_case("table-row-group") {
        Ok(Display::TableRowGroup)
    } else if value.eq_ignore_ascii_case("table-header-group") {
        Ok(Display::TableHeaderGroup)
    } else if value.eq_ignore_ascii_case("table-footer-group") {
        Ok(Display::TableFooterGroup)
    } else if value.eq_ignore_ascii_case("table-cell") {
        Ok(Display::TableCell)
    } else if value.eq_ignore_ascii_case("table-column") {
        Ok(Display::TableColumn)
    } else if value.eq_ignore_ascii_case("table-column-group") {
        Ok(Display::TableColumnGroup)
    } else if value.eq_ignore_ascii_case("flex") {
        Ok(Display::Flex)
    } else if value.eq_ignore_ascii_case("grid") {
        Ok(Display::Grid)
    } else if value.eq_ignore_ascii_case("list-item") {
        Ok(Display::ListItem)
    } else if value.eq_ignore_ascii_case("flow-root") {
        Ok(Display::Block)
    } else if value.eq_ignore_ascii_case("box") || value.eq_ignore_ascii_case("-webkit-box") {
        // Legacy flexbox container. Treat it as a block so descendants are
        // blockified; `-webkit-line-clamp` relies on this.
        Ok(Display::Block)
    } else {
        Err(ParseError::unexpected_token())
    }
}

fn parse_color(input: &mut Parser<'_>) -> Result<Color, ParseError<()>> {
    match input.next()? {
        Token::Ident(name) => {
            if name.eq_ignore_ascii_case("transparent") {
                Ok(Color::TRANSPARENT)
            } else {
                let lowercase = name.to_ascii_lowercase();
                let (red, green, blue) = cssparser::color::parse_named_color(&lowercase)
                    .map_err(|()| ParseError::unexpected_token())?;
                Ok(Color::rgb(red, green, blue))
            }
        }
        Token::IDHash(hash) | Token::Hash(hash) => {
            let (red, green, blue, alpha) = cssparser::color::parse_hash_color(hash.as_bytes())
                .map_err(|()| ParseError::unexpected_token())?;
            Ok(Color::rgba(red, green, blue, alpha))
        }
        Token::Function(name) => {
            let name = name.to_ascii_lowercase();
            input.parse_nested_block(|input| parse_color_function(&name, input))
        }
        _ => Err(ParseError::unexpected_token()),
    }
}

/// Parses the inside of an `rgb()` or `rgba()` function.
///
/// Both the legacy comma-separated syntax and the modern whitespace-separated
/// syntax with an optional `/ alpha` part are accepted.
fn parse_color_function(name: &str, input: &mut Parser<'_>) -> Result<Color, ParseError<()>> {
    if !name.eq_ignore_ascii_case("rgb") && !name.eq_ignore_ascii_case("rgba") {
        return Err(ParseError::unexpected_token());
    }

    let red = parse_color_channel(input)?;
    let comma_separated = input.try_parse(|input| input.expect_comma()).is_ok();
    let green = parse_color_channel(input)?;
    if comma_separated {
        input.expect_comma()?;
    }
    let blue = parse_color_channel(input)?;

    let has_alpha = if comma_separated {
        input.try_parse(|input| input.expect_comma()).is_ok()
    } else {
        input.try_parse(|input| input.expect_delim('/')).is_ok()
    };
    let alpha = if has_alpha {
        parse_color_alpha(input)?
    } else {
        1.0
    };
    input.expect_exhausted()?;

    Ok(Color::rgba(red, green, blue, alpha))
}

fn parse_color_channel(input: &mut Parser<'_>) -> Result<u8, ParseError<()>> {
    match input.next()? {
        Token::Number { value, .. } => Ok(value.clamp(0.0, 255.0).round() as u8),
        Token::Percentage { unit_value, .. } => {
            Ok((unit_value.clamp(0.0, 1.0) * 255.0).round() as u8)
        }
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_color_alpha(input: &mut Parser<'_>) -> Result<f32, ParseError<()>> {
    match input.next()? {
        Token::Number { value, .. } => Ok(value.clamp(0.0, 1.0)),
        Token::Percentage { unit_value, .. } => Ok(unit_value.clamp(0.0, 1.0)),
        _ => Err(ParseError::unexpected_token()),
    }
}

/// Parses a CSS `url(...)` token (quoted or unquoted) into its address.
fn parse_css_url(input: &mut Parser<'_>) -> Result<String, ParseError<()>> {
    match input.next()? {
        Token::UnquotedUrl(value) => Ok(value.to_string()),
        Token::Function(name) if name.eq_ignore_ascii_case("url") => {
            input.parse_nested_block(|input| match input.next()? {
                Token::UnquotedUrl(value) | Token::QuotedString(value) => Ok(value.to_string()),
                _ => Err(ParseError::unexpected_token()),
            })
        }
        _ => Err(ParseError::unexpected_token()),
    }
}

/// Discards the rest of a value, for the layers after the first one of a
/// multi-layer background (only the first layer is painted).
fn drain_rest_of_value(input: &mut Parser<'_>) {
    while input.next().is_ok() {}
}

/// Parses `background-image`, limited to `none`, one `linear-gradient()`,
/// or one `url(...)`.
fn parse_background_image(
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
fn parse_background_size(input: &mut Parser<'_>) -> Result<BackgroundSize, ParseError<()>> {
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
fn parse_repeat_keyword(input: &mut Parser<'_>) -> Result<BackgroundRepeat, ParseError<()>> {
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
fn parse_background_repeat(input: &mut Parser<'_>) -> Result<BackgroundRepeat, ParseError<()>> {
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
enum PositionAxis {
    XOnly,
    YOnly,
    Any,
}

/// Parses one `background-position` component: an edge/center keyword or a
/// length/percentage. Keywords resolve to percentages of the free space.
fn parse_position_component(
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
fn position_from_components(components: &[(PositionAxis, Dimension)]) -> BackgroundPosition {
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
fn parse_background_position(input: &mut Parser<'_>) -> Result<BackgroundPosition, ParseError<()>> {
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
fn parse_box_shadow(input: &mut Parser<'_>) -> Result<Vec<BoxShadow>, ParseError<()>> {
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
fn parse_object_fit(input: &mut Parser<'_>) -> Result<ObjectFit, ParseError<()>> {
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

fn parse_positive_number(input: &mut Parser<'_>) -> Result<f32, ParseError<()>> {
    match input.next()? {
        Token::Number { value, .. } if *value > 0.0 => Ok(*value),
        _ => Err(ParseError::unexpected_token()),
    }
}

/// Parses `aspect-ratio`: `auto`, a ratio (`16/9` or a bare number), or
/// `auto` followed by a ratio.
fn parse_aspect_ratio(input: &mut Parser<'_>) -> Result<Option<(f32, f32)>, ParseError<()>> {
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
fn parse_background_shorthand(input: &mut Parser<'_>) -> Result<Vec<Declaration>, ParseError<()>> {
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

fn parse_linear_gradient(input: &mut Parser<'_>) -> Result<LinearGradient, ParseError<()>> {
    let Token::Function(name) = input.next()? else {
        return Err(ParseError::unexpected_token());
    };
    if !name.eq_ignore_ascii_case("linear-gradient") {
        return Err(ParseError::unexpected_token());
    }
    input.parse_nested_block(parse_linear_gradient_body)
}

fn parse_linear_gradient_body(input: &mut Parser<'_>) -> Result<LinearGradient, ParseError<()>> {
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

fn parse_gradient_direction(input: &mut Parser<'_>) -> Result<GradientDirection, ParseError<()>> {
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

fn parse_gradient_angle(input: &mut Parser<'_>) -> Result<f32, ParseError<()>> {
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

fn parse_gradient_stop_position(input: &mut Parser<'_>) -> Result<f32, ParseError<()>> {
    match input.next()? {
        Token::Percentage { unit_value, .. } => Ok(*unit_value),
        Token::Number { value, .. } if *value == 0.0 => Ok(0.0),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_font_size(input: &mut Parser<'_>) -> Result<FontSizeSpec, ParseError<()>> {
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

fn parse_line_height(input: &mut Parser<'_>) -> Result<LineHeightSpec, ParseError<()>> {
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

fn parse_letter_spacing(input: &mut Parser<'_>) -> Result<LetterSpacingSpec, ParseError<()>> {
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

fn parse_word_spacing(input: &mut Parser<'_>) -> Result<f32, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("normal"))
        .is_ok()
    {
        return Ok(0.0);
    }
    parse_length(input)
}

fn parse_text_transform(input: &mut Parser<'_>) -> Result<TextTransform, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "none" => Ok(TextTransform::None),
        "uppercase" => Ok(TextTransform::Uppercase),
        "lowercase" => Ok(TextTransform::Lowercase),
        "capitalize" => Ok(TextTransform::Capitalize),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_text_decoration_line(input: &mut Parser<'_>) -> Result<TextDecoration, ParseError<()>> {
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

fn parse_text_decoration(input: &mut Parser<'_>) -> Result<TextDecoration, ParseError<()>> {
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

fn parse_font_style(input: &mut Parser<'_>) -> Result<FontStyle, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "normal" => Ok(FontStyle::Normal),
        "italic" | "oblique" => Ok(FontStyle::Italic),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_font_family(input: &mut Parser<'_>) -> Result<crate::style::FontFamily, ParseError<()>> {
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

fn parse_font_weight(input: &mut Parser<'_>) -> Result<FontWeight, ParseError<()>> {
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

fn parse_inset_edges(
    input: &mut Parser<'_>,
) -> Result<(Dimension, Dimension, Dimension, Dimension), ParseError<()>> {
    let top = parse_dimension(input)?;
    let right = input.try_parse(parse_dimension).unwrap_or(top);
    let bottom = input.try_parse(parse_dimension).unwrap_or(top);
    let left = input.try_parse(parse_dimension).unwrap_or(right);
    input.expect_exhausted()?;
    Ok((top, right, bottom, left))
}

fn parse_margins(input: &mut Parser<'_>) -> Result<Margins, ParseError<()>> {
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

fn parse_margin_value(input: &mut Parser<'_>) -> Result<MarginValue, ParseError<()>> {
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
fn parse_padding_edges(input: &mut Parser<'_>) -> Result<Padding, ParseError<()>> {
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

fn parse_padding_value(input: &mut Parser<'_>) -> Result<Dimension, ParseError<()>> {
    let dimension = parse_non_negative_dimension(input)?;
    if dimension == Dimension::Auto {
        return Err(ParseError::unexpected_token());
    }
    Ok(dimension)
}

fn parse_length(input: &mut Parser<'_>) -> Result<f32, ParseError<()>> {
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
fn parse_math_px(input: &mut Parser<'_>) -> Result<f32, ParseError<()>> {
    parse_math(input)?.into_px()
}

fn parse_math_dimension(input: &mut Parser<'_>) -> Result<Dimension, ParseError<()>> {
    parse_math(input)?.into_dimension()
}

/// The maximum number of arguments kept for `min()` and `max()`.
const MAX_MATH_ARGS: usize = 4;

/// Parses `calc()`, `min()`, `max()` or `clamp()`.
fn parse_math(input: &mut Parser<'_>) -> Result<CalcValue, ParseError<()>> {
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

fn parse_math_args(input: &mut Parser<'_>, op: MathOp) -> Result<CalcValue, ParseError<()>> {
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
enum CalcValue {
    Number(f32),
    Length { px: f32, percent: f32 },
    Min(Vec<CalcValue>),
    Max(Vec<CalcValue>),
    Clamp(Vec<CalcValue>),
}

impl CalcValue {
    fn add(self, other: Self) -> Result<Self, ParseError<()>> {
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

    fn sub(self, other: Self) -> Result<Self, ParseError<()>> {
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

    fn mul(self, other: Self) -> Result<Self, ParseError<()>> {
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

    fn div(self, other: Self) -> Result<Self, ParseError<()>> {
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

    fn into_dimension(self) -> Result<Dimension, ParseError<()>> {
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

fn length_dimension(px: f32, percent: f32) -> Dimension {
    if percent.abs() <= f32::EPSILON {
        Dimension::Px(px)
    } else if px.abs() <= f32::EPSILON {
        Dimension::Percent(percent)
    } else {
        Dimension::Calc(CalcLength { px, percent })
    }
}

fn math_dimension(op: MathOp, args: Vec<CalcValue>) -> Result<Dimension, ParseError<()>> {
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

fn parse_calc_sum(input: &mut Parser<'_>) -> Result<CalcValue, ParseError<()>> {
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

fn parse_calc_add_operator(input: &mut Parser<'_>) -> Option<char> {
    if input.try_parse(|input| input.expect_delim('+')).is_ok() {
        Some('+')
    } else if input.try_parse(|input| input.expect_delim('-')).is_ok() {
        Some('-')
    } else {
        None
    }
}

fn parse_calc_product(input: &mut Parser<'_>) -> Result<CalcValue, ParseError<()>> {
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

fn parse_calc_value(input: &mut Parser<'_>) -> Result<CalcValue, ParseError<()>> {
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

fn parse_non_negative_length(input: &mut Parser<'_>) -> Result<f32, ParseError<()>> {
    let value = parse_length(input)?;
    if value >= 0.0 {
        Ok(value)
    } else {
        Err(ParseError::unexpected_token())
    }
}

fn parse_dimension(input: &mut Parser<'_>) -> Result<Dimension, ParseError<()>> {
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

fn parse_non_negative_dimension(input: &mut Parser<'_>) -> Result<Dimension, ParseError<()>> {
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

fn parse_max_width(input: &mut Parser<'_>) -> Result<Dimension, ParseError<()>> {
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

fn parse_max_height(input: &mut Parser<'_>) -> Result<MaxHeight, ParseError<()>> {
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

fn parse_min_height(input: &mut Parser<'_>) -> Result<MinHeight, ParseError<()>> {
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
enum BorderComponent {
    Width,
    Style,
    Color,
}

fn parse_border(input: &mut Parser<'_>) -> Result<Declaration, ParseError<()>> {
    let (width, style, color) = parse_border_parts(input)?;
    Ok(Declaration::Border {
        width,
        style,
        color,
    })
}

fn parse_border_side_declaration(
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

fn side_from_name(name: &str) -> Option<Side> {
    match name {
        "top" => Some(Side::Top),
        "right" => Some(Side::Right),
        "bottom" => Some(Side::Bottom),
        "left" => Some(Side::Left),
        _ => None,
    }
}

fn parse_border_side(input: &mut Parser<'_>, side: Side) -> Result<Declaration, ParseError<()>> {
    let (width, style, color) = parse_border_parts(input)?;
    Ok(Declaration::BorderSide {
        side,
        width,
        style,
        color,
    })
}

fn parse_border_parts(input: &mut Parser<'_>) -> Result<(f32, BorderStyle, Color), ParseError<()>> {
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

fn parse_outline(input: &mut Parser<'_>) -> Result<Declaration, ParseError<()>> {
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

fn parse_border_radius(input: &mut Parser<'_>) -> Result<BorderRadius, ParseError<()>> {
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

fn parse_border_styles(input: &mut Parser<'_>) -> Result<BorderStyles, ParseError<()>> {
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

fn parse_border_colors(input: &mut Parser<'_>) -> Result<BorderColors, ParseError<()>> {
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

fn parse_border_widths(input: &mut Parser<'_>) -> Result<Edges, ParseError<()>> {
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

fn parse_border_width_value(input: &mut Parser<'_>) -> Result<f32, ParseError<()>> {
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

fn parse_border_style(input: &mut Parser<'_>) -> Result<BorderStyle, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "none" | "hidden" => Ok(BorderStyle::None),
        "solid" => Ok(BorderStyle::Solid),
        "dashed" => Ok(BorderStyle::Dashed),
        "dotted" => Ok(BorderStyle::Dotted),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_overflow(input: &mut Parser<'_>) -> Result<Overflow, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "visible" => Ok(Overflow::Visible),
        "hidden" | "clip" => Ok(Overflow::Hidden),
        "auto" => Ok(Overflow::Auto),
        "scroll" => Ok(Overflow::Scroll),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_scroll_snap_type(input: &mut Parser<'_>) -> Result<ScrollSnapType, ParseError<()>> {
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

fn parse_scroll_snap_align(input: &mut Parser<'_>) -> Result<ScrollSnapAlign, ParseError<()>> {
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

fn parse_text_align(input: &mut Parser<'_>) -> Result<TextAlign, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "left" | "start" | "justify" => Ok(TextAlign::Left),
        "center" => Ok(TextAlign::Center),
        "right" | "end" => Ok(TextAlign::Right),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_box_sizing(input: &mut Parser<'_>) -> Result<BoxSizing, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "content-box" => Ok(BoxSizing::ContentBox),
        "border-box" => Ok(BoxSizing::BorderBox),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_white_space(input: &mut Parser<'_>) -> Result<WhiteSpace, ParseError<()>> {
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

fn parse_overflow_wrap(input: &mut Parser<'_>) -> Result<OverflowWrap, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "normal" => Ok(OverflowWrap::Normal),
        "anywhere" => Ok(OverflowWrap::Anywhere),
        "break-word" => Ok(OverflowWrap::BreakWord),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_word_break(input: &mut Parser<'_>) -> Result<Option<OverflowWrap>, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "normal" | "keep-all" => Ok(None),
        "break-all" => Ok(Some(OverflowWrap::BreakAll)),
        "break-word" => Ok(Some(OverflowWrap::Anywhere)),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_vertical_align(input: &mut Parser<'_>) -> Result<VerticalAlign, ParseError<()>> {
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

fn parse_flex_direction(input: &mut Parser<'_>) -> Result<FlexDirection, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "row" => Ok(FlexDirection::Row),
        "row-reverse" => Ok(FlexDirection::RowReverse),
        "column" => Ok(FlexDirection::Column),
        "column-reverse" => Ok(FlexDirection::ColumnReverse),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_flex_wrap(input: &mut Parser<'_>) -> Result<FlexWrap, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "nowrap" => Ok(FlexWrap::NoWrap),
        "wrap" => Ok(FlexWrap::Wrap),
        "wrap-reverse" => Ok(FlexWrap::WrapReverse),
        _ => Err(ParseError::unexpected_token()),
    }
}

/// The maximum number of explicit grid tracks kept in one direction.
const MAX_GRID_TRACKS: usize = 64;

/// Parses the `grid-template` shorthand into rows, columns and named areas.
///
/// The `<rows> / <columns>` form is supported; quoted strings in the rows
/// part become a `grid-template-areas` value. This is the form used by site
/// shells such as Wikipedia's Vector skin.
fn parse_grid_template_shorthand(
    input: &mut Parser<'_>,
) -> Result<Vec<Declaration>, ParseError<()>> {
    let start = input.position();
    // Both halves are parsed from the slice, so drain the original parser.
    while input.next().is_ok() {}
    let value = input.slice_from(start);

    if value.trim().eq_ignore_ascii_case("none") {
        return Ok(vec![
            Declaration::GridTemplateRows(Vec::new()),
            Declaration::GridTemplateColumns(Vec::new()),
            Declaration::GridTemplateAreas(Vec::new()),
        ]);
    }

    let slash = find_grid_template_slash(value).ok_or_else(ParseError::unexpected_token)?;
    let (rows_part, columns_part) = value.split_at(slash);
    let columns_part = &columns_part[1..];

    let mut rows_parser = Parser::new(rows_part);
    let mut areas = Vec::new();
    let mut rows = Vec::new();
    while !rows_parser.is_exhausted() {
        if let Ok(row) = rows_parser.try_parse(|parser| {
            let Token::QuotedString(name) = parser.next()? else {
                return Err(ParseError::<()>::unexpected_token());
            };
            Ok(parse_grid_area_row(name.as_ref()))
        }) {
            areas.push(row);
            continue;
        }
        // Line names like `[header]` can appear in `grid-template`; ignore them
        // for now and keep parsing the track size that follows.
        if rows_parser
            .try_parse(|parser| {
                parser.expect_square_bracket_block()?;
                parser.parse_nested_block::<_, (), ParseError<()>>(|nested| {
                    while nested.next().is_ok() {}
                    Ok(())
                })
            })
            .is_ok()
        {
            continue;
        }
        rows.push(parse_grid_track_size(&mut rows_parser)?);
    }
    rows_parser.expect_exhausted()?;

    let mut columns_parser = Parser::new(columns_part);
    let columns = parse_grid_template(&mut columns_parser)?;

    if areas
        .first()
        .is_some_and(|first| areas.iter().any(|row| row.len() != first.len()))
    {
        return Err(ParseError::unexpected_token());
    }

    Ok(vec![
        Declaration::GridTemplateRows(rows),
        Declaration::GridTemplateColumns(columns),
        Declaration::GridTemplateAreas(areas),
    ])
}

/// Locates the `/` separating the two halves of a `grid-template` value,
/// ignoring slashes inside strings and functions such as `minmax()`.
fn find_grid_template_slash(value: &str) -> Option<usize> {
    let mut quote = None;
    let mut depth = 0_u32;
    let mut escaped = false;
    for (index, byte) in value.bytes().enumerate() {
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == delimiter {
                quote = None;
            }
            continue;
        }
        match byte {
            b'\'' | b'"' => quote = Some(byte),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'/' if depth == 0 => return Some(index),
            _ => {}
        }
    }
    None
}

/// Parses one quoted row of `grid-template-areas`.
fn parse_grid_area_row(name: &str) -> Vec<Box<str>> {
    name.split_ascii_whitespace()
        .map(|cell| {
            if cell.bytes().all(|byte| byte == b'.') {
                Box::<str>::from("")
            } else {
                Box::<str>::from(cell)
            }
        })
        .collect()
}

/// Parses `grid-template-columns` and `grid-template-rows`.
fn parse_grid_template(input: &mut Parser<'_>) -> Result<Vec<TrackSize>, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("none"))
        .is_ok()
    {
        return Ok(Vec::new());
    }
    let mut tracks = Vec::new();
    parse_grid_track_list(input, &mut tracks)?;
    input.expect_exhausted()?;
    Ok(tracks)
}

fn parse_grid_track_list(
    input: &mut Parser<'_>,
    tracks: &mut Vec<TrackSize>,
) -> Result<(), ParseError<()>> {
    while !input.is_exhausted() {
        if input
            .try_parse(|input| input.expect_function_matching("repeat"))
            .is_ok()
        {
            let (count, auto_fit, repeated) = input.parse_nested_block(|input| {
                let (count, auto_fit) = match input.next()? {
                    Token::Number {
                        int_value: Some(count),
                        ..
                    } if *count >= 1 => (Some(*count as usize), false),
                    Token::Ident(name) if name.eq_ignore_ascii_case("auto-fill") => (None, false),
                    Token::Ident(name) if name.eq_ignore_ascii_case("auto-fit") => (None, true),
                    _ => return Err(ParseError::unexpected_token()),
                };
                input.expect_comma()?;
                let mut repeated = Vec::new();
                parse_grid_track_list(input, &mut repeated)?;
                if repeated.is_empty() {
                    return Err(ParseError::unexpected_token());
                }
                Ok((count, auto_fit, repeated))
            })?;
            if repeated
                .iter()
                .any(|track| matches!(track, TrackSize::Repeat { .. }))
            {
                return Err(ParseError::unexpected_token());
            }
            match count {
                Some(count) => {
                    let added = count
                        .checked_mul(repeated.len())
                        .filter(|added| added + tracks.len() <= MAX_GRID_TRACKS)
                        .ok_or_else(ParseError::unexpected_token)?;
                    tracks.reserve(added);
                    for _ in 0..count {
                        tracks.extend(repeated.iter().cloned());
                    }
                }
                None => {
                    if tracks
                        .iter()
                        .any(|track| matches!(track, TrackSize::Repeat { .. }))
                        || tracks.len() >= MAX_GRID_TRACKS
                    {
                        return Err(ParseError::unexpected_token());
                    }
                    tracks.push(TrackSize::Repeat {
                        auto_fit,
                        tracks: repeated,
                    });
                }
            }
        } else {
            if tracks.len() == MAX_GRID_TRACKS {
                return Err(ParseError::unexpected_token());
            }
            tracks.push(parse_grid_track_size(input)?);
        }
    }
    Ok(())
}

fn parse_grid_track_size(input: &mut Parser<'_>) -> Result<TrackSize, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_function_matching("minmax"))
        .is_ok()
    {
        return input.parse_nested_block(|input| {
            let min = parse_grid_track_breadth(input)?;
            if matches!(min, TrackBreadth::Fr(_)) {
                return Err(ParseError::unexpected_token());
            }
            input.expect_comma()?;
            let max = parse_grid_track_breadth(input)?;
            input.expect_exhausted()?;
            // Preserve minmax() so fixed maxima (e.g. minmax(0, 59.25rem))
            // can shrink below their max when the container is smaller.
            Ok(TrackSize::MinMax { min, max })
        });
    }
    if input
        .try_parse(|input| input.expect_function_matching("fit-content"))
        .is_ok()
    {
        return input.parse_nested_block(|input| {
            let max = parse_grid_track_breadth(input)?;
            if matches!(max, TrackBreadth::Fr(_)) {
                return Err(ParseError::unexpected_token());
            }
            input.expect_exhausted()?;
            Ok(TrackSize::MinMax {
                min: TrackBreadth::Auto,
                max,
            })
        });
    }
    Ok(parse_grid_track_breadth(input)?.into_track_size())
}

fn parse_grid_track_breadth(input: &mut Parser<'_>) -> Result<TrackBreadth, ParseError<()>> {
    if let Ok(value) = input.try_parse(parse_math) {
        return Ok(TrackBreadth::Length(value.into_dimension()?));
    }
    match input.next()? {
        Token::Number { value, .. } if *value == 0.0 => Ok(TrackBreadth::Px(0.0)),
        Token::Percentage { unit_value, .. } if *unit_value >= 0.0 => {
            Ok(TrackBreadth::Percent(unit_value * 100.0))
        }
        Token::Dimension { value, unit, .. } if value.is_finite() && *value >= 0.0 => {
            if unit.eq_ignore_ascii_case("px") {
                Ok(TrackBreadth::Px(*value))
            } else if unit.eq_ignore_ascii_case("fr") {
                Ok(TrackBreadth::Fr(*value))
            } else if unit.eq_ignore_ascii_case("rem") {
                // Declarations containing `rem` are resolved to pixels before
                // this parser sees them.
                Ok(TrackBreadth::Px(*value))
            } else {
                Err(ParseError::unexpected_token())
            }
        }
        Token::Ident(name)
            if name.eq_ignore_ascii_case("auto")
                || name.eq_ignore_ascii_case("min-content")
                || name.eq_ignore_ascii_case("max-content") =>
        {
            Ok(TrackBreadth::Auto)
        }
        _ => Err(ParseError::unexpected_token()),
    }
}

#[derive(Clone, Copy)]
enum GridLine {
    Auto,
    Line(i32),
    Span(u16),
}

impl GridLine {
    fn parse(input: &mut Parser<'_>) -> Result<Self, ParseError<()>> {
        if input
            .try_parse(|input| input.expect_ident_matching("auto"))
            .is_ok()
        {
            return Ok(Self::Auto);
        }
        if input
            .try_parse(|input| input.expect_ident_matching("span"))
            .is_ok()
        {
            let span = input.expect_integer()?;
            return if (1..=MAX_GRID_TRACKS as i32).contains(&span) {
                Ok(Self::Span(span as u16))
            } else {
                Err(ParseError::unexpected_token())
            };
        }
        let line = input.expect_integer()?;
        if line != 0 && line.unsigned_abs() <= MAX_GRID_TRACKS as u32 {
            Ok(Self::Line(line))
        } else {
            Err(ParseError::unexpected_token())
        }
    }
}

/// Combines an optional start and end line into one axis placement.
fn placement_from_lines(first: Option<GridLine>, second: Option<GridLine>) -> GridPlacement {
    let Some(first) = first else {
        return GridPlacement::AUTO;
    };
    let Some(second) = second else {
        return match first {
            GridLine::Auto => GridPlacement::AUTO,
            GridLine::Line(line) => GridPlacement {
                start: Some(line),
                end: None,
                span: 1,
            },
            GridLine::Span(span) => GridPlacement {
                start: None,
                end: None,
                span,
            },
        };
    };

    match (first, second) {
        (GridLine::Line(start), GridLine::Line(end)) => GridPlacement {
            start: Some(start),
            end: Some(end),
            span: 1,
        },
        (GridLine::Line(start), GridLine::Span(span)) => GridPlacement {
            start: Some(start),
            end: None,
            span,
        },
        (GridLine::Span(span), GridLine::Line(end)) => GridPlacement {
            start: None,
            end: Some(end),
            span,
        },
        (GridLine::Line(start), GridLine::Auto) => GridPlacement {
            start: Some(start),
            end: None,
            span: 1,
        },
        (GridLine::Auto, GridLine::Line(end)) => GridPlacement {
            start: None,
            end: Some(end),
            span: 1,
        },
        (GridLine::Auto, GridLine::Span(span)) | (GridLine::Span(span), GridLine::Auto) => {
            GridPlacement {
                start: None,
                end: None,
                span,
            }
        }
        (GridLine::Auto, GridLine::Auto) => GridPlacement::AUTO,
        // Two spans describe no definite line; treat the declaration as invalid.
        (GridLine::Span(_), GridLine::Span(_)) => GridPlacement::AUTO,
    }
}

/// Parses `grid-column` and `grid-row`.
///
/// Accepts `auto`, a line number (negative lines count from the end),
/// `span <positive integer>`, and a `start / end` pair mixing those forms.
/// `1 / -1` spans every explicit track.
fn parse_grid_placement(input: &mut Parser<'_>) -> Result<GridPlacement, ParseError<()>> {
    let first = GridLine::parse(input)?;
    let second = if input.try_parse(|input| input.expect_delim('/')).is_ok() {
        Some(GridLine::parse(input)?)
    } else {
        None
    };
    Ok(placement_from_lines(Some(first), second))
}

/// Parses the `grid-area` shorthand into row and column placements.
///
/// A lone custom identifier names a `grid-template-areas` area. Otherwise the
/// four line slots are `row-start / column-start / row-end / column-end`;
/// missing slots stay `auto`, so `grid-area: 1 / 1` pins the item's top-left
/// corner.
fn parse_grid_area_declarations(
    input: &mut Parser<'_>,
) -> Result<Vec<Declaration>, ParseError<()>> {
    if let Ok(name) = input.try_parse(|input| {
        let name = input.expect_ident_cloned()?;
        if name.eq_ignore_ascii_case("auto") || name.eq_ignore_ascii_case("span") {
            return Err(ParseError::<()>::unexpected_token());
        }
        Ok(name)
    }) {
        return Ok(vec![Declaration::GridAreaName(name.as_ref().into())]);
    }

    let mut lines = Vec::with_capacity(4);
    loop {
        lines.push(GridLine::parse(input)?);
        if input.try_parse(|input| input.expect_delim('/')).is_err() {
            break;
        }
        if lines.len() == 4 {
            return Err(ParseError::unexpected_token());
        }
    }
    Ok(vec![
        Declaration::GridRow(placement_from_lines(
            lines.first().copied(),
            lines.get(2).copied(),
        )),
        Declaration::GridColumn(placement_from_lines(
            lines.get(1).copied(),
            lines.get(3).copied(),
        )),
    ])
}

/// Parses `grid-template-areas`.
///
/// Each quoted string is one row of whitespace-separated area names; a cell of
/// dots is empty. Every row must have the same number of cells. `none` clears
/// the template.
fn parse_grid_template_areas(input: &mut Parser<'_>) -> Result<Vec<Vec<Box<str>>>, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("none"))
        .is_ok()
    {
        return Ok(Vec::new());
    }

    let mut rows: Vec<Vec<Box<str>>> = Vec::new();
    while !input.is_exhausted() {
        let Token::QuotedString(value) = input.next()? else {
            return Err(ParseError::unexpected_token());
        };
        let row = parse_grid_area_row(value.as_ref());
        if row.is_empty() {
            return Err(ParseError::unexpected_token());
        }
        rows.push(row);
    }

    let Some(columns) = rows.first().map(Vec::len) else {
        return Err(ParseError::unexpected_token());
    };
    if rows.iter().any(|row| row.len() != columns) {
        return Err(ParseError::unexpected_token());
    }
    Ok(rows)
}

/// Parses `grid-auto-flow`.
///
/// Row flow is supported, including `dense`; the two keywords may appear in
/// either order. `column` is rejected so the declaration falls back to the
/// initial row flow instead of pretending to create implicit columns.
fn parse_grid_auto_flow(input: &mut Parser<'_>) -> Result<GridAutoFlow, ParseError<()>> {
    let mut row = false;
    let mut dense = false;
    while !input.is_exhausted() {
        let name = input.expect_ident()?.to_ascii_lowercase();
        match name.as_str() {
            "row" if !row => row = true,
            "dense" if !dense => dense = true,
            _ => return Err(ParseError::unexpected_token()),
        }
    }
    if !row && !dense {
        return Err(ParseError::unexpected_token());
    }
    Ok(if dense {
        GridAutoFlow::RowDense
    } else {
        GridAutoFlow::Row
    })
}

fn parse_flex_factor(input: &mut Parser<'_>) -> Result<f32, ParseError<()>> {
    let value = input.expect_number()?;
    if value.is_finite() && value >= 0.0 {
        Ok(value)
    } else {
        Err(ParseError::unexpected_token())
    }
}

fn parse_flex_basis(input: &mut Parser<'_>) -> Result<Dimension, ParseError<()>> {
    let basis = parse_dimension(input)?;
    let valid = match basis {
        Dimension::Px(value) | Dimension::Percent(value) => value >= 0.0,
        Dimension::Calc(value) => value.px >= 0.0 || value.percent > 0.0,
        Dimension::Math { .. }
        | Dimension::Auto
        | Dimension::MinContent
        | Dimension::MaxContent => true,
    };
    if valid {
        Ok(basis)
    } else {
        Err(ParseError::unexpected_token())
    }
}

/// Parses the `flex` shorthand into grow, shrink and basis.
///
/// The shorthand accepts the `none`, `auto` and `initial` keywords, one or two
/// non-negative numbers, and an optional basis. As in CSS, a number with no
/// explicit basis uses `0%`.
fn parse_flex(input: &mut Parser<'_>) -> Result<(f32, f32, Dimension), ParseError<()>> {
    if let Ok(ident) =
        input.try_parse(|input| input.expect_ident().map(|ident| ident.to_ascii_lowercase()))
    {
        return match ident.as_str() {
            "none" => Ok((0.0, 0.0, Dimension::Auto)),
            "auto" => Ok((1.0, 1.0, Dimension::Auto)),
            "initial" => Ok((0.0, 1.0, Dimension::Auto)),
            _ => Err(ParseError::unexpected_token()),
        };
    }

    let mut grow = None;
    let mut shrink = None;
    let mut basis = None;
    while !input.is_exhausted() {
        if grow.is_none()
            && let Ok(value) = input.try_parse(parse_flex_factor)
        {
            grow = Some(value);
            continue;
        }
        if shrink.is_none()
            && let Ok(value) = input.try_parse(parse_flex_factor)
        {
            shrink = Some(value);
            continue;
        }
        if basis.is_none() {
            basis = Some(parse_flex_basis(input)?);
            continue;
        }
        return Err(ParseError::unexpected_token());
    }

    if grow.is_none() && basis.is_none() {
        return Err(ParseError::unexpected_token());
    }
    Ok((
        grow.unwrap_or(1.0),
        shrink.unwrap_or(1.0),
        basis.unwrap_or(Dimension::Percent(0.0)),
    ))
}

fn parse_integer(input: &mut Parser<'_>) -> Result<i32, ParseError<()>> {
    input.expect_integer().map_err(Into::into)
}

fn parse_line_clamp(input: &mut Parser<'_>) -> Result<Option<u32>, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("none"))
        .is_ok()
    {
        return Ok(None);
    }
    let value = parse_integer(input)?;
    Ok(Some(value.max(0) as u32))
}

fn parse_gap(input: &mut Parser<'_>) -> Result<(f32, f32), ParseError<()>> {
    let row = parse_gap_length(input)?;
    let column = input.try_parse(parse_gap_length).unwrap_or(row);
    input.expect_exhausted()?;
    Ok((row, column))
}

fn parse_gap_length(input: &mut Parser<'_>) -> Result<f32, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("normal"))
        .is_ok()
    {
        return Ok(0.0);
    }
    parse_non_negative_length(input)
}

fn parse_justify_content(input: &mut Parser<'_>) -> Result<JustifyContent, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "flex-start" | "start" | "left" => Ok(JustifyContent::FlexStart),
        "flex-end" | "end" | "right" => Ok(JustifyContent::FlexEnd),
        "center" => Ok(JustifyContent::Center),
        "space-between" => Ok(JustifyContent::SpaceBetween),
        "space-around" => Ok(JustifyContent::SpaceAround),
        "space-evenly" => Ok(JustifyContent::SpaceEvenly),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_align_items(input: &mut Parser<'_>) -> Result<AlignItems, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "flex-start" | "start" => Ok(AlignItems::FlexStart),
        "flex-end" | "end" => Ok(AlignItems::FlexEnd),
        "center" => Ok(AlignItems::Center),
        "stretch" => Ok(AlignItems::Stretch),
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_align_self(input: &mut Parser<'_>) -> Result<AlignSelf, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "auto" => Ok(AlignSelf::Auto),
        "flex-start" | "start" => Ok(AlignSelf::FlexStart),
        "flex-end" | "end" => Ok(AlignSelf::FlexEnd),
        "center" => Ok(AlignSelf::Center),
        "stretch" => Ok(AlignSelf::Stretch),
        _ => Err(ParseError::unexpected_token()),
    }
}

/// Parses `justify-items`, the inline-axis alignment of grid items.
///
/// It reuses the `AlignItems` values; `normal` behaves like `stretch` for grid
/// items, and `left`/`right` map to the start/end edges.
fn parse_justify_items(input: &mut Parser<'_>) -> Result<AlignItems, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "normal" | "stretch" => Ok(AlignItems::Stretch),
        "flex-start" | "start" | "left" => Ok(AlignItems::FlexStart),
        "flex-end" | "end" | "right" => Ok(AlignItems::FlexEnd),
        "center" => Ok(AlignItems::Center),
        _ => Err(ParseError::unexpected_token()),
    }
}

/// Parses `justify-self`, the inline-axis alignment of one grid item.
fn parse_justify_self(input: &mut Parser<'_>) -> Result<AlignSelf, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "auto" => Ok(AlignSelf::Auto),
        "normal" | "stretch" => Ok(AlignSelf::Stretch),
        "flex-start" | "start" | "left" => Ok(AlignSelf::FlexStart),
        "flex-end" | "end" | "right" => Ok(AlignSelf::FlexEnd),
        "center" => Ok(AlignSelf::Center),
        _ => Err(ParseError::unexpected_token()),
    }
}

/// Parses the `content` property for `::before`/`::after` pseudo-elements.
///
/// A value is a sequence of literal strings, `attr()`, `counter()`,
/// `counters()` and `url()` atoms. `none` and `normal` alone mean no box;
/// other values are rejected so they cannot be mistaken for text.
fn parse_content(input: &mut Parser<'_>) -> Result<Content, ParseError<()>> {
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

fn parse_counter_atom(input: &mut Parser<'_>) -> Result<ContentAtom, ParseError<()>> {
    let name = input.expect_ident()?.to_string();
    let style = if input.expect_comma().is_ok() {
        parse_counter_style(input)?
    } else {
        CounterStyle::Decimal
    };
    Ok(ContentAtom::Counter { name, style })
}

fn parse_counters_atom(input: &mut Parser<'_>) -> Result<ContentAtom, ParseError<()>> {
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

fn parse_content_url(input: &mut Parser<'_>) -> Result<ContentAtom, ParseError<()>> {
    match input.next()? {
        Token::UnquotedUrl(value) | Token::QuotedString(value) => {
            Ok(ContentAtom::Image(value.to_string()))
        }
        _ => Err(ParseError::unexpected_token()),
    }
}

fn parse_counter_style(input: &mut Parser<'_>) -> Result<CounterStyle, ParseError<()>> {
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
fn parse_counter_changes(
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
