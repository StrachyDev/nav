// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use nav_dom::{Document, Element, Node, NodeData, NodeId};

use crate::program::StyleProgram;
use crate::selector::{INLINE_SPECIFICITY, PseudoElement};
use crate::style::{
    BorderColors, BorderRadius, BorderStyles, ComputedStyle, Declaration, Dimension, Display,
    Edges, LetterSpacingSpec, LineHeight, LineHeightSpec, MarginValue, Margins, MaxHeight,
    MinHeight, Padding,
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
        let program = StyleProgram::from_sheet_refs(sheets);
        Self::compute_with_program(document, &program, viewport_width)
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
        Self::compute_with(document, program, viewport_width)
    }

    fn compute_with(document: &Document, program: &StyleProgram, viewport_width: f32) -> Self {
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
        if let Some(root_element) = root_element {
            let context = ComputeContext {
                program,
                viewport_width,
                root_font_size,
            };
            let style = compute_style(document, root_element, &initial, &context, true);
            root_font_size = style.font_size;
            let pseudo = compute_pseudo_ids(document, root_element, &style, &context, &mut pool);
            let root_id = pool.intern(style);
            style_ids[root_element.index()] = root_id;
            pseudo_ids[root_element.index()] = pseudo;
            let context = ComputeContext {
                program,
                viewport_width,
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
                );
            }
        }

        let context = ComputeContext {
            program,
            viewport_width,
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
    root_font_size: f32,
}

fn compute_node(
    document: &Document,
    node: NodeId,
    parent_id: u32,
    context: &ComputeContext<'_>,
    style_ids: &mut [u32],
    pseudo_ids: &mut [[u32; 2]],
    pool: &mut StylePool,
) {
    let style = {
        let parent_style = pool.styles[parent_id as usize].as_ref();
        compute_style(document, node, parent_style, context, false)
    };
    let pseudo = compute_pseudo_ids(document, node, &style, context, pool);
    let id = pool.intern(style);
    style_ids[node.index()] = id;
    pseudo_ids[node.index()] = pseudo;

    for child in document.children(node) {
        compute_node(document, child, id, context, style_ids, pseudo_ids, pool);
    }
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
            style
        }
        NodeData::Comment(_) => parent_style.clone(),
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

/// Computes and interns the `::before`/`::after` styles generated by an
/// element. Absent pseudo-elements use [`NO_PSEUDO_STYLE`].
fn compute_pseudo_ids(
    document: &Document,
    node: NodeId,
    element_style: &ComputedStyle,
    context: &ComputeContext<'_>,
    pool: &mut StylePool,
) -> [u32; 2] {
    let mut ids = [NO_PSEUDO_STYLE; 2];
    if !element_style.pseudo_element {
        return ids;
    }
    let Some(NodeData::Element(element)) = document.node(node).map(Node::data) else {
        return ids;
    };
    for pseudo in [PseudoElement::Before, PseudoElement::After] {
        let style = compute_cascade(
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
        if let Some(slot) = pseudo.index() {
            ids[slot] = pool.intern(style);
        }
    }
    ids
}

/// Whether any applicable rule targets a pseudo-element of `node`.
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
        context.program.media_matches(rule, context.viewport_width)
            && context.program.selectors(rule).iter().any(|selector| {
                selector
                    .pseudo_element()
                    .is_some_and(|pseudo| selector.matches_pseudo(document, node, pseudo))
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

    context.program.candidates(element, &mut candidates);
    for &rule_index in &candidates {
        let rule = context.program.rule(rule_index);
        if !context.program.media_matches(rule, context.viewport_width) {
            continue;
        }
        let specificity = context
            .program
            .selectors(rule)
            .iter()
            .filter(|selector| selector.matches_with(document, node, pseudo))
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
    style.background_image.is_some().hash(hasher);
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
