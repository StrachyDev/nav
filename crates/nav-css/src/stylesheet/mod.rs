// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fmt;
use std::sync::Arc;
use std::sync::OnceLock;

use cssparser::{
    AtRuleParser, DeclarationParser, Parser, QualifiedRuleParser, RuleBodyItemParser,
    RuleBodyParser, StyleSheetParser,
};
use nav_dom::{Document, HTML_NAMESPACE, Node, NodeData, NodeId};

use crate::selector::Selector;
use crate::style::{CustomDeclaration, Declaration};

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
    /// Presentational hints (e.g. HTML width/height attributes). They behave
    /// like author rules but lose to any real author declaration.
    AuthorPresentational,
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

mod declarations;
mod font_face;
mod media;
mod rules;
mod values;

pub(super) use declarations::*;
pub(super) use font_face::*;
pub(super) use media::*;
pub(super) use rules::*;
pub(super) use values::*;
