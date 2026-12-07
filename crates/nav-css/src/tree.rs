// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;

use nav_dom::{Document, Element, Node, NodeData, NodeId};

use crate::selector::INLINE_SPECIFICITY;
use crate::style::{ComputedStyle, Declaration, Display};
use crate::stylesheet::{Origin, StyleSheet, parse_style_attribute, user_agent_stylesheet};

/// Computed styles indexed by node.
#[derive(Debug)]
pub struct StyleTree {
    styles: HashMap<NodeId, ComputedStyle>,
}

impl StyleTree {
    /// Computes styles for `document`, using the user-agent stylesheet and
    /// `sheets` as author stylesheets.
    pub fn compute(document: &Document, sheets: &[StyleSheet]) -> Self {
        let user_agent = user_agent_stylesheet();
        let mut all_sheets = Vec::with_capacity(sheets.len() + 1);
        all_sheets.push(user_agent);
        all_sheets.extend(sheets.iter());

        Self::compute_with(document, &all_sheets)
    }

    fn compute_with(document: &Document, sheets: &[&StyleSheet]) -> Self {
        let root_style = ComputedStyle::initial();
        let mut styles = HashMap::new();
        styles.insert(document.root(), root_style.clone());

        for child in document.children(document.root()) {
            compute_node(document, child, &root_style, sheets, &mut styles);
        }

        Self { styles }
    }

    /// Returns the computed style for `node`.
    pub fn get(&self, node: NodeId) -> Option<&ComputedStyle> {
        self.styles.get(&node)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Priority {
    important: bool,
    origin: Origin,
    specificity: u32,
    order: usize,
}

fn compute_node(
    document: &Document,
    node: NodeId,
    parent_style: &ComputedStyle,
    sheets: &[&StyleSheet],
    styles: &mut HashMap<NodeId, ComputedStyle>,
) {
    let Some(data) = document.node(node).map(Node::data) else {
        return;
    };

    let style = match data {
        NodeData::Element(element) => {
            compute_element(document, node, element, parent_style, sheets)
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
    };

    styles.insert(node, style.clone());

    for child in document.children(node) {
        compute_node(document, child, &style, sheets, styles);
    }
}

fn compute_element(
    document: &Document,
    node: NodeId,
    element: &Element,
    parent_style: &ComputedStyle,
    sheets: &[&StyleSheet],
) -> ComputedStyle {
    let mut matched = Vec::new();
    let mut order = 0;
    let mut candidates = Vec::new();

    for sheet in sheets {
        sheet.candidates(element, &mut candidates);
        for &rule_index in &candidates {
            let rule = &sheet.rules[rule_index];
            let specificity = rule
                .selectors
                .iter()
                .filter(|selector| selector.matches(document, node))
                .map(|selector| selector.specificity())
                .max();
            let Some(specificity) = specificity else {
                continue;
            };

            for declaration in &rule.declarations {
                matched.push((
                    Priority {
                        important: declaration.important,
                        origin: sheet.origin,
                        specificity,
                        order,
                    },
                    declaration.clone(),
                ));
                order += 1;
            }
        }
    }

    if let Some(text) = element.attribute("style") {
        for declaration in parse_style_attribute(text) {
            matched.push((
                Priority {
                    important: declaration.important,
                    origin: Origin::Author,
                    specificity: INLINE_SPECIFICITY,
                    order,
                },
                declaration,
            ));
            order += 1;
        }
    }

    matched.sort_by_key(|(priority, _)| *priority);

    let mut style = ComputedStyle::inherited_from(parent_style);

    // Custom properties are resolved lazily, so they must all be in place
    // before any `var()` reference is substituted, whatever the source order.
    for (_, declaration) in &matched {
        if matches!(declaration.declaration, Declaration::Custom { .. }) {
            style.apply(&declaration.declaration);
        }
    }
    for (_, declaration) in matched {
        if matches!(declaration.declaration, Declaration::Custom { .. }) {
            continue;
        }
        style.apply(&declaration.declaration);
    }
    style
}
