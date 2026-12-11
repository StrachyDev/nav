// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_dom::{Document, Element, Node, NodeData, NodeId};

use crate::program::StyleProgram;
use crate::selector::INLINE_SPECIFICITY;
use crate::style::{ComputedStyle, Declaration, Display, LetterSpacingSpec, LineHeightSpec};
use crate::stylesheet::{Origin, StyleSheet, parse_style_attribute};

/// Default viewport width used to evaluate media queries.
pub const DEFAULT_VIEWPORT_WIDTH: f32 = 800.0;

/// Computed styles indexed by node.
#[derive(Debug)]
pub struct StyleTree {
    /// One style per arena slot, indexed by `NodeId::index`. Using a dense
    /// vector avoids the hash buckets and hashing cost of a map.
    styles: Vec<ComputedStyle>,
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
        let mut styles = vec![initial.clone(); document.node_count()];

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
            styles[root_element.index()] = style.clone();
            let context = ComputeContext {
                program,
                viewport_width,
                root_font_size,
            };
            for child in document.children(root_element) {
                compute_node(document, child, &style, &context, &mut styles);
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
            compute_node(document, child, &initial, &context, &mut styles);
        }

        Self { styles }
    }

    /// Returns the computed style for `node`.
    pub fn get(&self, node: NodeId) -> Option<&ComputedStyle> {
        self.styles.get(node.index())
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
    parent_style: &ComputedStyle,
    context: &ComputeContext<'_>,
    styles: &mut [ComputedStyle],
) {
    let style = compute_style(document, node, parent_style, context, false);
    styles[node.index()] = style.clone();

    for child in document.children(node) {
        compute_node(document, child, &style, context, styles);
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
            .filter(|selector| selector.matches(document, node))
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
        if matches!(declaration, Declaration::Custom { .. }) {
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
        if matches!(declaration, Declaration::Custom { .. }) {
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
