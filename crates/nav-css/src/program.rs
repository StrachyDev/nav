// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use nav_dom::Element;

use crate::selector::{Selector, SelectorKey};
use crate::style::{BackgroundImage, Content, ContentAtom, CustomDeclaration, Declaration};
use crate::stylesheet::{MediaCondition, Origin, StyleRule, StyleSheet, user_agent_stylesheet};

/// A compiled CSS program used by the cascade and by later edits.
///
/// Rules, selectors, declarations and media conditions live in flat arenas.
/// Rules refer to their slices with `Range<u32>` instead of owning vectors, and
/// a single index holds the candidate rules keyed by their rightmost compound.
/// The raw CSS sources are retained for debugging and for the future CSSOM.
#[derive(Debug)]
pub struct StyleProgram {
    pub(crate) rules: Vec<CompiledRule>,
    pub(crate) selectors: Vec<Selector>,
    pub(crate) declarations: Vec<CompiledDeclaration>,
    media: Vec<MediaCondition>,
    index: StyleIndex,
    sources: Vec<Arc<str>>,
    font_faces: Vec<crate::stylesheet::FontFaceRule>,
    has_interaction_state: bool,
}

/// One rule in a [`StyleProgram`].
#[derive(Debug)]
pub(crate) struct CompiledRule {
    pub(crate) selectors: Range<u32>,
    pub(crate) declarations: Range<u32>,
    pub(crate) media: Range<u32>,
    pub(crate) origin: Origin,
    /// Index into the program's sources, for diagnostics and the CSSOM.
    pub(crate) source: u32,
}

/// One declaration in a [`StyleProgram`].
#[derive(Debug)]
pub(crate) struct CompiledDeclaration {
    pub(crate) declaration: Declaration,
    pub(crate) important: bool,
}

impl StyleProgram {
    /// Compiles author stylesheets into one program, retaining their sources.
    ///
    /// The user-agent rules are prepended so the cascade only has to walk one
    /// program. The input sheets are consumed; their parser AST is not kept.
    pub fn from_stylesheets(sheets: Vec<StyleSheet>) -> Self {
        let mut builder = ProgramBuilder::new();
        builder.push_sheet_ref(user_agent_stylesheet());
        for sheet in sheets {
            builder.push_sheet(sheet);
        }
        builder.finish()
    }

    /// Compiles borrowed stylesheets, cloning their rules.
    ///
    /// This backs the `StyleTree::compute` convenience API; page loading uses
    /// [`StyleProgram::from_stylesheets`] to move the parsed rules instead.
    pub(crate) fn from_sheet_refs(sheets: &[StyleSheet]) -> Self {
        let mut builder = ProgramBuilder::new();
        builder.push_sheet_ref(user_agent_stylesheet());
        for sheet in sheets {
            builder.push_sheet_ref(sheet);
        }
        builder.finish()
    }

    /// Returns the distinct URLs used by `content: url(...)`, in source order.
    ///
    /// Page loading uses this to fetch generated images; media conditions are
    /// ignored here so a later resize cannot reveal an unfetched image.
    pub fn content_image_urls(&self) -> Vec<&str> {
        let mut urls: Vec<&str> = Vec::new();
        for declaration in &self.declarations {
            if let Declaration::Content(Content::Atoms(atoms)) = &declaration.declaration {
                for atom in atoms {
                    if let ContentAtom::Image(url) = atom
                        && !urls.contains(&url.as_str())
                    {
                        urls.push(url);
                    }
                }
            }
        }
        urls
    }

    /// Returns the distinct URLs used by `background-image: url(...)`, in
    /// source order, for the same reason as [`Self::content_image_urls`].
    pub fn background_image_urls(&self) -> Vec<&str> {
        let mut urls: Vec<&str> = Vec::new();
        for declaration in &self.declarations {
            if let Declaration::BackgroundImage(Some(BackgroundImage::Url(url))) =
                &declaration.declaration
                && !urls.contains(&url.as_str())
            {
                urls.push(url);
            }
        }
        urls
    }

    /// Returns the distinct URLs used by `mask-image: url(...)`, in
    /// source order, for the same reason as [`Self::content_image_urls`].
    pub fn mask_image_urls(&self) -> Vec<&str> {
        let mut urls: Vec<&str> = Vec::new();
        for declaration in &self.declarations {
            if let Declaration::MaskImage(Some(BackgroundImage::Url(url))) =
                &declaration.declaration
                && !urls.contains(&url.as_str())
            {
                urls.push(url);
            }
        }
        urls
    }

    /// Parsed `@font-face` rules from all author stylesheets.
    pub fn font_faces(&self) -> &[crate::stylesheet::FontFaceRule] {
        &self.font_faces
    }

    /// Whether any selector depends on `:hover`, `:focus`, or `:active`.
    pub fn has_interaction_state(&self) -> bool {
        self.has_interaction_state
    }

    /// Returns the number of author stylesheets compiled into the program.
    pub fn source_count(&self) -> usize {
        self.sources.len().saturating_sub(1)
    }

    /// Returns the CSS source that produced the rule at `index`.
    pub fn rule_source(&self, index: usize) -> Option<&str> {
        let rule = self.rules.get(index)?;
        self.sources
            .get(rule.source as usize)
            .map(|source| &**source)
    }

    /// Appends the rules that could match `element`, in source order.
    pub(crate) fn candidates(&self, element: &Element, out: &mut Vec<u32>) {
        self.index.candidates(element, out);
    }

    pub(crate) fn rule(&self, index: u32) -> &CompiledRule {
        &self.rules[index as usize]
    }

    pub(crate) fn selectors(&self, rule: &CompiledRule) -> &[Selector] {
        &self.selectors[rule.selectors.start as usize..rule.selectors.end as usize]
    }

    pub(crate) fn declarations(&self, rule: &CompiledRule) -> &[CompiledDeclaration] {
        &self.declarations[rule.declarations.start as usize..rule.declarations.end as usize]
    }

    pub(crate) fn media_matches(
        &self,
        rule: &CompiledRule,
        viewport_width: f32,
        prefers_dark: bool,
    ) -> bool {
        self.media[rule.media.start as usize..rule.media.end as usize]
            .iter()
            .all(|condition| condition.matches(viewport_width, prefers_dark))
    }

    pub(crate) fn declaration_count(&self) -> usize {
        self.declarations.len()
    }
}

/// Lookup tables for candidate rules, keyed by the rightmost selector.
#[derive(Debug, Default)]
struct StyleIndex {
    by_id: HashMap<Box<str>, Vec<u32>>,
    by_class: HashMap<Box<str>, Vec<u32>>,
    by_tag: HashMap<Box<str>, Vec<u32>>,
    universal: Vec<u32>,
}

impl StyleIndex {
    fn build(rules: &[CompiledRule], selectors: &[Selector]) -> Self {
        let mut index = Self::default();
        for (rule_index, rule) in rules.iter().enumerate() {
            let rule_index = u32::try_from(rule_index).expect("too many CSS rules");
            for selector in &selectors[rule.selectors.start as usize..rule.selectors.end as usize] {
                match selector.key() {
                    SelectorKey::Id(id) => push_rule(&mut index.by_id, id, rule_index),
                    SelectorKey::Class(class) => push_rule(&mut index.by_class, class, rule_index),
                    SelectorKey::Tag(tag) => {
                        let tag = tag.to_ascii_lowercase();
                        push_rule(&mut index.by_tag, &tag, rule_index);
                    }
                    SelectorKey::Universal => index.universal.push(rule_index),
                }
            }
        }
        index
    }

    fn candidates(&self, element: &Element, out: &mut Vec<u32>) {
        out.clear();
        out.extend_from_slice(&self.universal);
        if let Some(id) = element.attribute("id")
            && let Some(rules) = self.by_id.get(id)
        {
            out.extend_from_slice(rules);
        }
        if let Some(classes) = element.attribute("class") {
            for class in classes.split_ascii_whitespace() {
                if let Some(rules) = self.by_class.get(class) {
                    out.extend_from_slice(rules);
                }
            }
        }
        let tag = element.name().to_ascii_lowercase();
        if let Some(rules) = self.by_tag.get(tag.as_str()) {
            out.extend_from_slice(rules);
        }
        out.sort_unstable();
        out.dedup();
    }
}

fn push_rule(map: &mut HashMap<Box<str>, Vec<u32>>, key: &str, rule: u32) {
    if let Some(rules) = map.get_mut(key) {
        rules.push(rule);
    } else {
        map.insert(key.into(), vec![rule]);
    }
}

#[derive(Default)]
struct ProgramBuilder {
    rules: Vec<CompiledRule>,
    selectors: Vec<Selector>,
    declarations: Vec<CompiledDeclaration>,
    media: Vec<MediaCondition>,
    sources: Vec<Arc<str>>,
    /// Shared strings for the raw custom-property declarations.
    strings: HashSet<Arc<str>>,
    font_faces: Vec<crate::stylesheet::FontFaceRule>,
    has_interaction_state: bool,
}

impl ProgramBuilder {
    fn new() -> Self {
        Self::default()
    }

    fn push_sheet(&mut self, sheet: StyleSheet) {
        let StyleSheet {
            origin,
            rules,
            font_faces,
            source,
        } = sheet;
        let source = self.add_source(source);
        self.push_rules(source, origin, rules);
        self.font_faces.extend(font_faces);
    }

    fn push_sheet_ref(&mut self, sheet: &StyleSheet) {
        let source = self.add_source(Arc::clone(&sheet.source));
        self.push_rules(source, sheet.origin, sheet.rules.iter().cloned());
        self.font_faces.extend(sheet.font_faces.iter().cloned());
    }

    fn add_source(&mut self, source: Arc<str>) -> u32 {
        let index = u32::try_from(self.sources.len()).expect("too many stylesheets");
        self.sources.push(source);
        index
    }

    /// Shares equal custom-property names and values across the program.
    ///
    /// The interner only lives while compiling; the arenas keep the `Arc`s.
    fn intern(&mut self, value: Arc<str>) -> Arc<str> {
        if let Some(existing) = self.strings.get(value.as_ref()) {
            return Arc::clone(existing);
        }
        self.strings.insert(Arc::clone(&value));
        value
    }

    fn push_rules(
        &mut self,
        source: u32,
        origin: Origin,
        rules: impl IntoIterator<Item = StyleRule>,
    ) {
        for rule in rules {
            let selector_start = self.selectors.len();
            for selector in rule.selectors {
                self.has_interaction_state |= selector.uses_interaction_state();
                self.selectors.push(selector);
            }
            let selector_end = self.selectors.len();

            let declaration_start = self.declarations.len();
            for parsed in rule.declarations {
                let important = parsed.important;
                let declaration = match parsed.declaration {
                    Declaration::Custom(custom) => {
                        let CustomDeclaration { name, value } = *custom;
                        Declaration::Custom(Box::new(CustomDeclaration {
                            name: self.intern(name),
                            value: self.intern(value),
                        }))
                    }
                    Declaration::Pending(custom) => {
                        let CustomDeclaration { name, value } = *custom;
                        Declaration::Pending(Box::new(CustomDeclaration {
                            name: self.intern(name),
                            value: self.intern(value),
                        }))
                    }
                    declaration => declaration,
                };
                self.declarations.push(CompiledDeclaration {
                    declaration,
                    important,
                });
            }
            let declaration_end = self.declarations.len();

            let media_start = self.media.len();
            self.media.extend(rule.media);
            let media_end = self.media.len();

            self.rules.push(CompiledRule {
                selectors: to_range(selector_start, selector_end),
                declarations: to_range(declaration_start, declaration_end),
                media: to_range(media_start, media_end),
                origin,
                source,
            });
        }
    }

    fn finish(mut self) -> StyleProgram {
        let index = StyleIndex::build(&self.rules, &self.selectors);
        self.sources.shrink_to_fit();
        self.rules.shrink_to_fit();
        self.selectors.shrink_to_fit();
        self.declarations.shrink_to_fit();
        self.media.shrink_to_fit();
        StyleProgram {
            rules: self.rules,
            selectors: self.selectors,
            declarations: self.declarations,
            media: self.media,
            index,
            sources: self.sources,
            font_faces: self.font_faces,
            has_interaction_state: self.has_interaction_state,
        }
    }
}

fn to_range(start: usize, end: usize) -> Range<u32> {
    u32::try_from(start).expect("too many CSS values")
        ..u32::try_from(end).expect("too many CSS values")
}
