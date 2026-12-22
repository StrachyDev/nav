// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use nav_dom::{Document, Element, Node, NodeData, NodeId};

use crate::program::StyleProgram;
use crate::selector::{INLINE_SPECIFICITY, InteractionState, PseudoElement};
use crate::style::{
    BackgroundImage, BorderColors, BorderRadius, BorderStyles, ComputedStyle, Content, ContentAtom,
    CounterStyle, Declaration, Dimension, Display, Edges, LetterSpacingSpec, LineHeight,
    LineHeightSpec, MarginValue, Margins, MaxHeight, MinHeight, Padding,
};
use crate::stylesheet::{Origin, ParsedDeclaration, StyleSheet, parse_style_attribute};

/// Default viewport width used to evaluate media queries.
pub const DEFAULT_VIEWPORT_WIDTH: f32 = 800.0;

/// Sentinel for an absent pseudo-element style. Style id zero is the shared
/// initial style, so it cannot double as "no pseudo-element".
const NO_PSEUDO_STYLE: u32 = u32::MAX;

/// Computed styles indexed by node.
///
/// Equal computed styles are stored once: most elements on a page share a small
/// number of styles, so a dense list of unique styles plus one `u32` id per node
/// uses far less memory than one full [`ComputedStyle`] per element. Each unique
/// style is reference counted so layout can keep a handle instead of copying the
/// style per box. The tree is currently immutable; a later mutation API must
/// copy a style before changing it rather than editing a shared entry in place.
#[derive(Debug)]
pub struct StyleTree {
    /// Unique computed styles.
    styles: Vec<Arc<ComputedStyle>>,
    /// One index into `styles` per arena slot, indexed by `NodeId::index`.
    style_ids: Vec<u32>,
    /// Generated pseudo-element styles per arena slot: `[::before, ::after]`.
    /// [`NO_PSEUDO_STYLE`] means no rule generated that pseudo-element.
    pseudo_ids: Vec<[u32; 2]>,
}

impl StyleTree {
    /// Computes styles for `document`, using the user-agent stylesheet and
    /// `sheets` as author stylesheets.
    ///
    /// Media queries are evaluated against [`DEFAULT_VIEWPORT_WIDTH`]. Use
    /// [`StyleTree::compute_with_viewport`] for another width.
    ///
    /// This convenience path compiles the parsed sheets into a temporary
    /// [`StyleProgram`]; page loading builds one program and calls
    /// [`StyleTree::compute_with_program`] instead.
    pub fn compute(document: &Document, sheets: &[StyleSheet]) -> Self {
        let program = StyleProgram::from_sheet_refs(sheets);
        Self::compute_with_program(document, &program, DEFAULT_VIEWPORT_WIDTH)
    }

    /// Computes styles, evaluating media queries against `viewport_width`.
    pub fn compute_with_viewport(
        document: &Document,
        sheets: &[StyleSheet],
        viewport_width: f32,
    ) -> Self {
        Self::compute_with_media(document, sheets, viewport_width, false)
    }

    /// Computes styles, evaluating media queries against `viewport_width` and
    /// the user's `prefers-color-scheme` setting.
    pub fn compute_with_media(
        document: &Document,
        sheets: &[StyleSheet],
        viewport_width: f32,
        prefers_dark: bool,
    ) -> Self {
        Self::compute_with_interaction(
            document,
            sheets,
            viewport_width,
            prefers_dark,
            InteractionState::default(),
        )
    }

    /// Computes styles for a viewport, color scheme and interaction state.
    pub fn compute_with_interaction(
        document: &Document,
        sheets: &[StyleSheet],
        viewport_width: f32,
        prefers_dark: bool,
        interaction: InteractionState,
    ) -> Self {
        let program = StyleProgram::from_sheet_refs(sheets);
        Self::compute_with_program_and_interaction(
            document,
            &program,
            viewport_width,
            prefers_dark,
            interaction,
        )
    }

    /// Computes styles from an already compiled [`StyleProgram`].
    ///
    /// The program holds the user-agent and author rules, so changing the
    /// viewport only re-evaluates its media conditions; the CSS is not parsed
    /// again.
    pub fn compute_with_program(
        document: &Document,
        program: &StyleProgram,
        viewport_width: f32,
    ) -> Self {
        Self::compute_with_program_and_media(document, program, viewport_width, false)
    }

    /// Computes styles from a compiled program for a viewport width and color
    /// scheme preference.
    pub fn compute_with_program_and_media(
        document: &Document,
        program: &StyleProgram,
        viewport_width: f32,
        prefers_dark: bool,
    ) -> Self {
        Self::compute_with_program_and_interaction(
            document,
            program,
            viewport_width,
            prefers_dark,
            InteractionState::default(),
        )
    }

    /// Computes styles from a compiled program for a viewport, color scheme and
    /// interaction state.
    pub fn compute_with_program_and_interaction(
        document: &Document,
        program: &StyleProgram,
        viewport_width: f32,
        prefers_dark: bool,
        interaction: InteractionState,
    ) -> Self {
        Self::compute_with(document, program, viewport_width, prefers_dark, interaction)
    }

    fn compute_with(
        document: &Document,
        program: &StyleProgram,
        viewport_width: f32,
        prefers_dark: bool,
        interaction: InteractionState,
    ) -> Self {
        let initial = ComputedStyle::initial();
        let mut pool = StylePool::new(&initial);
        let mut style_ids = vec![0u32; document.node_count()];
        let mut pseudo_ids = vec![[NO_PSEUDO_STYLE; 2]; document.node_count()];

        let root_element = document.children(document.root()).find(|&node| {
            matches!(
                document.node(node).map(Node::data),
                Some(NodeData::Element(_))
            )
        });

        // `rem` in `font-size` on the root element refers to the initial font
        // size. Once the root element is computed, its size becomes the
        // reference for every descendant and for its own other properties.
        let mut root_font_size = initial.font_size;
        let mut counters = Counters::default();
        if let Some(root_element) = root_element {
            let context = ComputeContext {
                program,
                viewport_width,
                prefers_dark,
                interaction,
                root_font_size,
            };
            let mut style = compute_style(document, root_element, &initial, &context, true);
            resolve_element_content(document, root_element, &mut style, &counters);
            root_font_size = style.font_size;
            counters.enter(&style);
            // `::before` is generated before the element's children, so it
            // sees only counters set on ancestors and the element itself.
            compute_pseudo(
                document,
                root_element,
                &style,
                PseudoElement::Before,
                &context,
                &mut pool,
                &counters,
                &mut pseudo_ids,
            );
            let root_id = pool.intern(style);
            style_ids[root_element.index()] = root_id;
            let context = ComputeContext {
                program,
                viewport_width,
                prefers_dark,
                interaction,
                root_font_size,
            };
            for child in document.children(root_element) {
                compute_node(
                    document,
                    child,
                    root_id,
                    &context,
                    &mut style_ids,
                    &mut pseudo_ids,
                    &mut pool,
                    &mut counters,
                );
            }
            // `::after` comes last, after descendants have incremented the
            // counters; its style needs the originating element's style again.
            let root_style = Arc::clone(&pool.styles[root_id as usize]);
            compute_pseudo(
                document,
                root_element,
                &root_style,
                PseudoElement::After,
                &context,
                &mut pool,
                &counters,
                &mut pseudo_ids,
            );
            counters.leave();
        }

        let context = ComputeContext {
            program,
            viewport_width,
            prefers_dark,
            interaction,
            root_font_size,
        };
        for child in document.children(document.root()) {
            if Some(child) == root_element {
                continue;
            }
            compute_node(
                document,
                child,
                0,
                &context,
                &mut style_ids,
                &mut pseudo_ids,
                &mut pool,
                &mut counters,
            );
        }

        Self {
            styles: pool.styles,
            style_ids,
            pseudo_ids,
        }
    }

    /// Returns the computed style for `node`.
    pub fn get(&self, node: NodeId) -> Option<&ComputedStyle> {
        let id = *self.style_ids.get(node.index())? as usize;
        self.styles.get(id).map(Arc::as_ref)
    }

    /// Returns a shared handle to the computed style for `node`.
    ///
    /// Layout stores these handles per box, so equal styles stay shared instead
    /// of being copied.
    pub fn shared(&self, node: NodeId) -> Option<Arc<ComputedStyle>> {
        let id = *self.style_ids.get(node.index())? as usize;
        self.styles.get(id).cloned()
    }

    /// Returns the computed style generated for a pseudo-element of `node`.
    pub fn pseudo(&self, node: NodeId, pseudo: PseudoElement) -> Option<&ComputedStyle> {
        let slot = pseudo.index()?;
        let id = *self.pseudo_ids.get(node.index())?.get(slot)?;
        if id == NO_PSEUDO_STYLE {
            return None;
        }
        self.styles.get(id as usize).map(Arc::as_ref)
    }

    /// Returns a shared handle to a generated pseudo-element style.
    pub fn shared_pseudo(&self, node: NodeId, pseudo: PseudoElement) -> Option<Arc<ComputedStyle>> {
        let slot = pseudo.index()?;
        let id = *self.pseudo_ids.get(node.index())?.get(slot)?;
        if id == NO_PSEUDO_STYLE {
            return None;
        }
        self.styles.get(id as usize).cloned()
    }

    /// Returns how many distinct computed styles the tree retains.
    ///
    /// This is a diagnostic for memory work: it shows how much style
    /// deduplication saved for a given document.
    pub fn unique_style_count(&self) -> usize {
        self.styles.len()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Priority {
    important: bool,
    origin: Origin,
    specificity: u32,
    order: usize,
}

/// Values shared by every node during one style computation.
struct ComputeContext<'a> {
    program: &'a StyleProgram,
    viewport_width: f32,
    prefers_dark: bool,
    interaction: InteractionState,
    root_font_size: f32,
}

#[allow(clippy::too_many_arguments)]
fn compute_node(
    document: &Document,
    node: NodeId,
    parent_id: u32,
    context: &ComputeContext<'_>,
    style_ids: &mut [u32],
    pseudo_ids: &mut [[u32; 2]],
    pool: &mut StylePool,
    counters: &mut Counters,
) {
    let mut style = {
        let parent_style = pool.styles[parent_id as usize].as_ref();
        compute_style(document, node, parent_style, context, false)
    };
    resolve_element_content(document, node, &mut style, counters);
    counters.enter(&style);
    compute_pseudo(
        document,
        node,
        &style,
        PseudoElement::Before,
        context,
        pool,
        counters,
        pseudo_ids,
    );
    let id = pool.intern(style);
    style_ids[node.index()] = id;

    for child in document.children(node) {
        compute_node(
            document, child, id, context, style_ids, pseudo_ids, pool, counters,
        );
    }

    let element_style = Arc::clone(&pool.styles[id as usize]);
    compute_pseudo(
        document,
        node,
        &element_style,
        PseudoElement::After,
        context,
        pool,
        counters,
        pseudo_ids,
    );
    counters.leave();
}

/// Non-element nodes inherit presentation values from their parent but must
/// not replay its counter declarations or generate content of their own.
fn clear_generation(style: &mut ComputedStyle) {
    style.counter_reset.clear();
    style.counter_increment.clear();
    style.pending_content = None;
    style.content = None;
    style.content_image = None;
    style.pseudo_element = false;
}

fn compute_style(
    document: &Document,
    node: NodeId,
    parent_style: &ComputedStyle,
    context: &ComputeContext<'_>,
    is_root: bool,
) -> ComputedStyle {
    let Some(data) = document.node(node).map(Node::data) else {
        return ComputedStyle::initial();
    };

    match data {
        NodeData::Element(element) => {
            compute_element(document, node, element, parent_style, context, is_root)
        }
        NodeData::Text(_) => {
            let mut style = parent_style.clone();
            style.display = Display::Inline;
            // Text nodes cannot be aligned independently: they follow the
            // inline box that contains them.
            style.vertical_align = crate::style::VerticalAlign::Baseline;
            clear_generation(&mut style);
            style
        }
        NodeData::Comment(_) => {
            let mut style = parent_style.clone();
            clear_generation(&mut style);
            style
        }
        NodeData::Doctype(_) | NodeData::Document => ComputedStyle::initial(),
    }
}

fn compute_element(
    document: &Document,
    node: NodeId,
    element: &Element,
    parent_style: &ComputedStyle,
    context: &ComputeContext<'_>,
    is_root: bool,
) -> ComputedStyle {
    let inline = element
        .attribute("style")
        .map(parse_style_attribute)
        .unwrap_or_default();
    let mut style = compute_cascade(
        document,
        node,
        element,
        parent_style,
        context,
        is_root,
        &inline,
        None,
    );
    style.pseudo_element = has_pseudo_rules(document, node, element, context);
    style
}

/// Computes and interns the style generated by one pseudo-element. Absent
/// pseudo-elements keep [`NO_PSEUDO_STYLE`] in their slot.
#[allow(clippy::too_many_arguments)]
fn compute_pseudo(
    document: &Document,
    node: NodeId,
    element_style: &ComputedStyle,
    pseudo: PseudoElement,
    context: &ComputeContext<'_>,
    pool: &mut StylePool,
    counters: &Counters,
    pseudo_ids: &mut [[u32; 2]],
) {
    if !element_style.pseudo_element {
        return;
    }
    let Some(slot) = pseudo.index() else {
        return;
    };
    let Some(NodeData::Element(element)) = document.node(node).map(Node::data) else {
        return;
    };
    let mut style = compute_cascade(
        document,
        node,
        element,
        element_style,
        context,
        false,
        // Inline declarations target the element itself, never its
        // pseudo-elements.
        &[],
        Some(pseudo),
    );
    resolve_pending_content(element, &mut style, counters);
    pseudo_ids[node.index()][slot] = pool.intern(style);
}

/// Resolves `content` declarations on the element itself. Normal documents do
/// not layout that value, but computed styles still expose the resolved text.
fn resolve_element_content(
    document: &Document,
    node: NodeId,
    style: &mut ComputedStyle,
    counters: &Counters,
) {
    if style.pending_content.is_none() {
        return;
    }
    if let Some(NodeData::Element(element)) = document.node(node).map(Node::data) {
        resolve_pending_content(element, style, counters);
    } else {
        style.pending_content = None;
    }
}

/// Counter scopes in document order. Each element pushes a scope, so nested
/// `counter-reset` shadows an outer counter of the same name while
/// `counters()` still sees every open value.
#[derive(Default)]
struct Counters {
    scopes: Vec<HashMap<String, i32>>,
}

impl Counters {
    fn enter(&mut self, style: &ComputedStyle) {
        self.scopes.push(HashMap::new());
        for change in &style.counter_reset {
            self.scopes
                .last_mut()
                .expect("counter scope")
                .insert(change.name.clone(), change.value);
        }
        for change in &style.counter_increment {
            self.bump(&change.name, change.value);
        }
    }

    fn bump(&mut self, name: &str, amount: i32) {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(value) = scope.get_mut(name) {
                *value += amount;
                return;
            }
        }
        self.scopes
            .last_mut()
            .expect("counter scope")
            .insert(name.to_owned(), amount);
    }

    fn current(&self, name: &str) -> i32 {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).copied())
            .unwrap_or(0)
    }

    fn values(&self, name: &str) -> Vec<i32> {
        self.scopes
            .iter()
            .filter_map(|scope| scope.get(name).copied())
            .collect()
    }

    fn leave(&mut self) {
        self.scopes.pop();
    }
}

/// Turns the parsed `content` atoms into the text and optional image stored in
/// the computed style, using the originating element's attributes and the
/// current counter values.
fn resolve_pending_content(element: &Element, style: &mut ComputedStyle, counters: &Counters) {
    let Some(pending) = style.pending_content.take() else {
        return;
    };
    let Content::Atoms(atoms) = pending else {
        style.content = None;
        style.content_image = None;
        return;
    };

    let mut text = String::new();
    let mut image = None;
    for atom in atoms {
        match atom {
            ContentAtom::Text(value) => text.push_str(&value),
            ContentAtom::Attr(name) => {
                if let Some(value) = element.attribute(&name) {
                    text.push_str(value);
                }
            }
            ContentAtom::Counter { name, style } => {
                text.push_str(&format_counter(counters.current(&name), style));
            }
            ContentAtom::Counters {
                name,
                separator,
                style,
            } => {
                let parts: Vec<String> = counters
                    .values(&name)
                    .into_iter()
                    .map(|value| format_counter(value, style))
                    .collect();
                text.push_str(&parts.join(&separator));
            }
            ContentAtom::Image(url) => image = Some(url),
        }
    }
    style.content = (!text.is_empty()).then_some(text);
    style.content_image = image;
}

fn format_counter(value: i32, style: CounterStyle) -> String {
    match style {
        CounterStyle::Decimal => value.to_string(),
        CounterStyle::None => String::new(),
        CounterStyle::LowerAlpha => alphabetic_counter(value, false),
        CounterStyle::UpperAlpha => alphabetic_counter(value, true),
        CounterStyle::LowerRoman => roman_counter(value, false),
        CounterStyle::UpperRoman => roman_counter(value, true),
    }
}

fn alphabetic_counter(value: i32, uppercase: bool) -> String {
    if value <= 0 {
        return String::new();
    }
    let mut digits = Vec::new();
    let mut remaining = value;
    while remaining > 0 {
        let digit = (remaining - 1) % 26;
        digits.push((b'a' + digit as u8) as char);
        remaining = (remaining - 1) / 26;
    }
    digits.reverse();
    let text: String = digits.into_iter().collect();
    if uppercase { text.to_uppercase() } else { text }
}

fn roman_counter(value: i32, uppercase: bool) -> String {
    if value <= 0 {
        return String::new();
    }
    const DIGITS: [(i32, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut remaining = value;
    let mut text = String::new();
    for (amount, glyphs) in DIGITS {
        while remaining >= amount {
            text.push_str(glyphs);
            remaining -= amount;
        }
    }
    if uppercase { text.to_uppercase() } else { text }
}

/// Whether any applicable rule targets a pseudo-element of `node`.
fn presentational_hints(element: &Element, pseudo: Option<PseudoElement>) -> Vec<Declaration> {
    if pseudo.is_some() {
        return Vec::new();
    }
    if element.namespace() != nav_dom::HTML_NAMESPACE {
        return Vec::new();
    }
    let name = element.name();
    let maps_dimensions = matches!(
        name,
        "img"
            | "video"
            | "canvas"
            | "embed"
            | "object"
            | "iframe"
            | "table"
            | "td"
            | "th"
            | "col"
            | "colgroup"
    );
    if !maps_dimensions {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Some(value) = element.attribute("width") {
        if let Some(dim) = parse_presentational_length(value) {
            out.push(Declaration::Width(dim));
        }
    }
    if let Some(value) = element.attribute("height") {
        if let Some(dim) = parse_presentational_length(value) {
            out.push(Declaration::Height(dim));
        }
    }
    out
}

fn parse_presentational_length(value: &str) -> Option<Dimension> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if let Some(percent) = value.strip_suffix('%') {
        let n: f32 = percent.trim().parse().ok()?;
        if n.is_finite() && n >= 0.0 {
            return Some(Dimension::Percent(n));
        }
        return None;
    }
    // Accept plain numbers (possibly with decimal). Ignore "px" suffix etc for
    // robustness, though HTML width/height attributes are number-valued.
    let numeric = value.strip_suffix("px").unwrap_or(value).trim();
    let n: f32 = numeric.parse().ok()?;
    if n.is_finite() && n >= 0.0 {
        return Some(Dimension::Px(n));
    }
    None
}

fn has_pseudo_rules(
    document: &Document,
    node: NodeId,
    element: &Element,
    context: &ComputeContext<'_>,
) -> bool {
    let mut candidates = Vec::new();
    context.program.candidates(element, &mut candidates);
    candidates.into_iter().any(|rule_index| {
        let rule = context.program.rule(rule_index);
        context
            .program
            .media_matches(rule, context.viewport_width, context.prefers_dark)
            && context.program.selectors(rule).iter().any(|selector| {
                selector.pseudo_element().is_some_and(|pseudo| {
                    selector.matches_pseudo(document, node, pseudo, &context.interaction)
                })
            })
    })
}

/// Applies the cascade for one target: the element itself or one of its
/// generated pseudo-elements.
#[allow(clippy::too_many_arguments)]
fn compute_cascade(
    document: &Document,
    node: NodeId,
    element: &Element,
    parent_style: &ComputedStyle,
    context: &ComputeContext<'_>,
    is_root: bool,
    inline: &[ParsedDeclaration],
    pseudo: Option<PseudoElement>,
) -> ComputedStyle {
    let mut matched: Vec<(Priority, &Declaration)> = Vec::new();
    let mut candidates = Vec::new();
    let presentational = presentational_hints(element, pseudo);

    for (offset, declaration) in presentational.iter().enumerate() {
        matched.push((
            Priority {
                important: false,
                origin: Origin::AuthorPresentational,
                specificity: 0,
                order: offset,
            },
            declaration,
        ));
    }

    context.program.candidates(element, &mut candidates);
    for &rule_index in &candidates {
        let rule = context.program.rule(rule_index);
        if !context
            .program
            .media_matches(rule, context.viewport_width, context.prefers_dark)
        {
            continue;
        }
        let specificity = context
            .program
            .selectors(rule)
            .iter()
            .filter(|selector| selector.matches_with(document, node, pseudo, &context.interaction))
            .map(|selector| selector.specificity())
            .max();
        let Some(specificity) = specificity else {
            continue;
        };

        for (offset, declaration) in context.program.declarations(rule).iter().enumerate() {
            matched.push((
                Priority {
                    important: declaration.important,
                    origin: rule.origin,
                    specificity,
                    order: rule.declarations.start as usize + offset,
                },
                &declaration.declaration,
            ));
        }
    }

    for (offset, declaration) in inline.iter().enumerate() {
        matched.push((
            Priority {
                important: declaration.important,
                origin: Origin::Author,
                specificity: INLINE_SPECIFICITY,
                order: context.program.declaration_count() + offset,
            },
            &declaration.declaration,
        ));
    }

    matched.sort_by_key(|(priority, _)| *priority);

    let mut style = ComputedStyle::inherited_from(parent_style);
    let parent_font_size = parent_style.font_size;
    let mut pending_line_height: Option<LineHeightSpec> = None;
    let mut pending_letter_spacing: Option<LetterSpacingSpec> = None;

    // Custom properties are resolved lazily, so they must all be in place
    // before any `var()` reference is substituted, whatever the source order.
    for (_, declaration) in &matched {
        if matches!(declaration, Declaration::Custom(_)) {
            style.apply(
                declaration,
                parent_font_size,
                context.root_font_size,
                &mut pending_line_height,
                &mut pending_letter_spacing,
            );
        }
    }
    for (_, declaration) in matched {
        if matches!(declaration, Declaration::Custom(_)) {
            continue;
        }
        style.apply(
            declaration,
            parent_font_size,
            context.root_font_size,
            &mut pending_line_height,
            &mut pending_letter_spacing,
        );
    }

    let rem_reference = if is_root {
        style.font_size
    } else {
        context.root_font_size
    };

    // Relative line-heights and letter spacing use the element's own final
    // font size, so they cannot be resolved before all declarations have been
    // applied. On the root element `rem` refers to its own computed size, not
    // the initial one that `rem` in `font-size` uses.
    if let Some(spec) = pending_line_height {
        style.line_height = spec.resolve(style.font_size, rem_reference);
    }
    if let Some(spec) = pending_letter_spacing {
        style.letter_spacing = spec.resolve(style.font_size, rem_reference);
    }
    style
}

/// Stores one [`ComputedStyle`] per distinct value.
///
/// Interning happens while computing the tree, so the temporary per-node styles
/// are never all alive at once. The fingerprint is only a bucket selector: full
/// equality decides whether two styles are actually the same.
struct StylePool {
    styles: Vec<Arc<ComputedStyle>>,
    buckets: HashMap<u64, Vec<u32>>,
}

impl StylePool {
    fn new(initial: &ComputedStyle) -> Self {
        let mut pool = Self {
            styles: Vec::new(),
            buckets: HashMap::new(),
        };
        let id = pool.intern(initial.clone());
        debug_assert_eq!(id, 0);
        pool
    }

    fn intern(&mut self, style: ComputedStyle) -> u32 {
        let key = fingerprint(&style);
        let Self { styles, buckets } = self;
        let bucket = buckets.entry(key).or_default();
        for &id in bucket.iter() {
            if styles[id as usize].as_ref() == &style {
                return id;
            }
        }
        let id = u32::try_from(styles.len()).expect("too many distinct computed styles");
        styles.push(Arc::new(style));
        bucket.push(id);
        id
    }
}

/// Hashes a cheap subset of a style. Equal styles always produce equal keys;
/// collisions are resolved by comparing the full style.
fn fingerprint(style: &ComputedStyle) -> u64 {
    let mut hasher = DefaultHasher::new();
    hash_style(style, &mut hasher);
    hasher.finish()
}

fn hash_style(style: &ComputedStyle, hasher: &mut impl Hasher) {
    std::mem::discriminant(&style.display).hash(hasher);
    std::mem::discriminant(&style.position).hash(hasher);
    std::mem::discriminant(&style.float).hash(hasher);
    std::mem::discriminant(&style.clear).hash(hasher);
    hash_dimension(style.top, hasher);
    hash_dimension(style.right, hasher);
    hash_dimension(style.bottom, hasher);
    hash_dimension(style.left, hasher);
    hash_color(style.color, hasher);
    hash_color(style.background_color, hasher);
    match &style.background_image {
        None => 0u8.hash(hasher),
        Some(BackgroundImage::Gradient(_)) => 1u8.hash(hasher),
        Some(BackgroundImage::Url(url)) => {
            2u8.hash(hasher);
            url.hash(hasher);
        }
    }
    std::mem::discriminant(&style.background_size).hash(hasher);
    if let crate::style::BackgroundSize::Explicit(width, height) = style.background_size {
        hash_dimension(width, hasher);
        hash_dimension(height, hasher);
    }
    hash_dimension(style.background_position.x, hasher);
    hash_dimension(style.background_position.y, hasher);
    std::mem::discriminant(&style.background_repeat).hash(hasher);
    style.font_size.to_bits().hash(hasher);
    std::mem::discriminant(&style.font_weight).hash(hasher);
    std::mem::discriminant(&style.font_style).hash(hasher);
    hash_line_height(style.line_height, hasher);
    style.line_clamp.hash(hasher);
    style.letter_spacing.to_bits().hash(hasher);
    std::mem::discriminant(&style.text_transform).hash(hasher);
    style.text_decoration.underline.hash(hasher);
    style.text_decoration.overline.hash(hasher);
    style.text_decoration.line_through.hash(hasher);
    hash_dimension(style.width, hasher);
    hash_dimension(style.height, hasher);
    hash_dimension(style.min_width, hasher);
    hash_dimension(style.max_width, hasher);
    hash_max_height(style.max_height, hasher);
    hash_min_height(style.min_height, hasher);
    hash_margins(style.margin, hasher);
    hash_padding(style.padding, hasher);
    hash_edges(style.border_width, hasher);
    hash_border_styles(style.border_style, hasher);
    hash_border_colors(style.border_color, hasher);
    hash_border_radius(style.border_radius, hasher);
    style.outline_width.to_bits().hash(hasher);
    std::mem::discriminant(&style.outline_style).hash(hasher);
    hash_color(style.outline_color, hasher);
    style.outline_offset.to_bits().hash(hasher);
    std::mem::discriminant(&style.overflow).hash(hasher);
    std::mem::discriminant(&style.overflow_x).hash(hasher);
    std::mem::discriminant(&style.overflow_y).hash(hasher);
    style.opacity.to_bits().hash(hasher);
    std::mem::discriminant(&style.visibility).hash(hasher);
    style.z_index.hash(hasher);
    std::mem::discriminant(&style.object_fit).hash(hasher);
    hash_dimension(style.object_position.x, hasher);
    hash_dimension(style.object_position.y, hasher);
    match style.aspect_ratio {
        None => 0u8.hash(hasher),
        Some((width, height)) => {
            1u8.hash(hasher);
            width.to_bits().hash(hasher);
            height.to_bits().hash(hasher);
        }
    }
    style.box_shadow.len().hash(hasher);
    for shadow in &style.box_shadow {
        shadow.offset_x.to_bits().hash(hasher);
        shadow.offset_y.to_bits().hash(hasher);
        shadow.blur.to_bits().hash(hasher);
        shadow.spread.to_bits().hash(hasher);
        match shadow.color {
            Some(color) => hash_color(color, hasher),
            None => 0u8.hash(hasher),
        }
        shadow.inset.hash(hasher);
    }
    std::mem::discriminant(&style.scroll_snap_type).hash(hasher);
    std::mem::discriminant(&style.scroll_snap_align).hash(hasher);
    std::mem::discriminant(&style.text_align).hash(hasher);
    std::mem::discriminant(&style.box_sizing).hash(hasher);
    std::mem::discriminant(&style.white_space).hash(hasher);
    std::mem::discriminant(&style.flex_direction).hash(hasher);
    std::mem::discriminant(&style.flex_wrap).hash(hasher);
    style.flex_grow.to_bits().hash(hasher);
    style.flex_shrink.to_bits().hash(hasher);
    hash_dimension(style.flex_basis, hasher);
    style.row_gap.to_bits().hash(hasher);
    style.column_gap.to_bits().hash(hasher);
    style.grid_template_columns.len().hash(hasher);
    style.grid_template_rows.len().hash(hasher);
    style.grid_column_start.hash(hasher);
    style.grid_column_end.hash(hasher);
    style.grid_column_span.hash(hasher);
    style.grid_row_start.hash(hasher);
    style.grid_row_end.hash(hasher);
    style.grid_row_span.hash(hasher);
    style.grid_template_areas.len().hash(hasher);
    style.grid_area_name.is_some().hash(hasher);
    std::mem::discriminant(&style.grid_auto_flow).hash(hasher);
    std::mem::discriminant(&style.justify_items).hash(hasher);
    std::mem::discriminant(&style.justify_self).hash(hasher);
    std::mem::discriminant(&style.justify_content).hash(hasher);
    std::mem::discriminant(&style.align_items).hash(hasher);
    std::mem::discriminant(&style.align_self).hash(hasher);
    style.order.hash(hasher);
    style.content.hash(hasher);
    style.content_image.hash(hasher);
    style.pending_content.is_some().hash(hasher);
    style.pseudo_element.hash(hasher);
    style.custom_properties.fingerprint().hash(hasher);
}

fn hash_color(color: crate::style::Color, hasher: &mut impl Hasher) {
    color.red.hash(hasher);
    color.green.hash(hasher);
    color.blue.hash(hasher);
    color.alpha.hash(hasher);
}

fn hash_dimension(value: Dimension, hasher: &mut impl Hasher) {
    match value {
        Dimension::Auto => 0u8.hash(hasher),
        Dimension::Px(px) => {
            1u8.hash(hasher);
            px.to_bits().hash(hasher);
        }
        Dimension::Percent(percent) => {
            2u8.hash(hasher);
            percent.to_bits().hash(hasher);
        }
        Dimension::Calc(calc) => {
            3u8.hash(hasher);
            calc.px.to_bits().hash(hasher);
            calc.percent.to_bits().hash(hasher);
        }
        Dimension::Math { op, args, count } => {
            4u8.hash(hasher);
            std::mem::discriminant(&op).hash(hasher);
            count.hash(hasher);
            for arg in &args[..count as usize] {
                arg.px.to_bits().hash(hasher);
                arg.percent.to_bits().hash(hasher);
            }
        }
        Dimension::MinContent => 5u8.hash(hasher),
        Dimension::MaxContent => 6u8.hash(hasher),
    }
}

fn hash_line_height(value: LineHeight, hasher: &mut impl Hasher) {
    match value {
        LineHeight::Normal => 0u8.hash(hasher),
        LineHeight::Number(factor) => {
            1u8.hash(hasher);
            factor.to_bits().hash(hasher);
        }
        LineHeight::Px(px) => {
            2u8.hash(hasher);
            px.to_bits().hash(hasher);
        }
    }
}

fn hash_max_height(value: MaxHeight, hasher: &mut impl Hasher) {
    match value {
        MaxHeight::None => 0u8.hash(hasher),
        MaxHeight::Px(px) => {
            1u8.hash(hasher);
            px.to_bits().hash(hasher);
        }
        MaxHeight::Vh(vh) => {
            2u8.hash(hasher);
            vh.to_bits().hash(hasher);
        }
    }
}

fn hash_min_height(value: MinHeight, hasher: &mut impl Hasher) {
    match value {
        MinHeight::Auto => 0u8.hash(hasher),
        MinHeight::Px(px) => {
            1u8.hash(hasher);
            px.to_bits().hash(hasher);
        }
        MinHeight::Vh(vh) => {
            2u8.hash(hasher);
            vh.to_bits().hash(hasher);
        }
    }
}

fn hash_margins(value: Margins, hasher: &mut impl Hasher) {
    hash_margin(value.top, hasher);
    hash_margin(value.right, hasher);
    hash_margin(value.bottom, hasher);
    hash_margin(value.left, hasher);
}

fn hash_margin(value: MarginValue, hasher: &mut impl Hasher) {
    match value {
        MarginValue::Auto => 0u8.hash(hasher),
        MarginValue::Px(px) => {
            1u8.hash(hasher);
            px.to_bits().hash(hasher);
        }
        MarginValue::Percent(percent) => {
            2u8.hash(hasher);
            percent.to_bits().hash(hasher);
        }
    }
}

fn hash_padding(value: Padding, hasher: &mut impl Hasher) {
    hash_dimension(value.top, hasher);
    hash_dimension(value.right, hasher);
    hash_dimension(value.bottom, hasher);
    hash_dimension(value.left, hasher);
}

fn hash_edges(value: Edges, hasher: &mut impl Hasher) {
    value.top.to_bits().hash(hasher);
    value.right.to_bits().hash(hasher);
    value.bottom.to_bits().hash(hasher);
    value.left.to_bits().hash(hasher);
}

fn hash_border_radius(value: BorderRadius, hasher: &mut impl Hasher) {
    value.top_left.to_bits().hash(hasher);
    value.top_right.to_bits().hash(hasher);
    value.bottom_right.to_bits().hash(hasher);
    value.bottom_left.to_bits().hash(hasher);
}

fn hash_border_styles(value: BorderStyles, hasher: &mut impl Hasher) {
    std::mem::discriminant(&value.top).hash(hasher);
    std::mem::discriminant(&value.right).hash(hasher);
    std::mem::discriminant(&value.bottom).hash(hasher);
    std::mem::discriminant(&value.left).hash(hasher);
}

fn hash_border_colors(value: BorderColors, hasher: &mut impl Hasher) {
    hash_color(value.top, hasher);
    hash_color(value.right, hasher);
    hash_color(value.bottom, hasher);
    hash_color(value.left, hasher);
}
