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

pub(super) fn contains_var_function(value: &str) -> bool {
    value
        .as_bytes()
        .windows(4)
        .any(|window| window.eq_ignore_ascii_case(b"var("))
}

/// Returns whether `value` contains a `rem` unit outside quoted strings.
pub(super) fn contains_rem_unit(value: &str) -> bool {
    rem_unit_ranges(value).next().is_some()
}

/// Replaces CSS `rem` units with pixels.
pub(super) fn resolve_rem_units(value: &str, root_font_size: f32) -> String {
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
pub(super) fn rem_unit_ranges(value: &str) -> RemUnitRanges<'_> {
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

pub(super) fn is_number_start(bytes: &[u8], index: usize) -> bool {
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

pub(super) fn split_important(raw: &str) -> (String, bool) {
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
pub(super) fn last_unquoted_bang(value: &str) -> Option<usize> {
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

mod values;
pub(super) use values::*;
