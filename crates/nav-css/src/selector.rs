// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use cssparser::{ParseError, Parser, Token, parse_nth};
use nav_dom::{Document, HTML_NAMESPACE, Node, NodeData, NodeId};

const ID_SPECIFICITY: u32 = 1 << 20;
const CLASS_SPECIFICITY: u32 = 1 << 10;
const TYPE_SPECIFICITY: u32 = 1;

/// Specificity given to declarations in a `style` attribute.
pub(crate) const INLINE_SPECIFICITY: u32 = u32::MAX;

/// Transient UI state used by `:hover`, `:focus` and `:active`.
///
/// The host sets the node under the pointer, the focused control and the node
/// being activated. Ancestors of the hovered or active node also match, as in
/// CSS. The state is not persisted in the document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InteractionState {
    pub hovered: Option<NodeId>,
    pub focused: Option<NodeId>,
    pub active: Option<NodeId>,
}

/// A pseudo-element a selector can target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PseudoElement {
    Before,
    After,
    /// A pseudo-element Nav does not generate; selectors using it never match.
    Unsupported,
}

impl PseudoElement {
    fn from_name(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "before" => Self::Before,
            "after" => Self::After,
            _ => Self::Unsupported,
        }
    }

    /// Slot in `StyleTree`'s per-node pseudo style pair.
    pub(crate) fn index(self) -> Option<usize> {
        match self {
            Self::Before => Some(0),
            Self::After => Some(1),
            Self::Unsupported => None,
        }
    }
}

/// A selector composed of compound selectors joined by combinators.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Selector {
    compounds: Box<[CompoundSelector]>,
    /// `combinators[i]` joins `compounds[i]` (left) to `compounds[i + 1]`.
    combinators: Box<[Combinator]>,
    specificity: u32,
}

/// How a compound selector relates to the compound on its right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Combinator {
    Descendant,
    Child,
    NextSibling,
    SubsequentSibling,
}

/// A selector whose leftmost end is anchored to a reference element, as used by
/// `:has(...)`.
///
/// `:has(> img)` stores a [`Combinator::Child`] leading combinator and the
/// `img` selector. Without an explicit leading combinator, the relationship is
/// a descendant one.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RelativeSelector {
    leading: Combinator,
    selector: Selector,
}

/// Looks at the next token without consuming it.
fn peek_token<'i>(input: &mut Parser<'i>) -> Option<Token<'i>> {
    let mut token = None;
    let _ = input.try_parse(|input| -> Result<(), ()> {
        token = input.next_including_whitespace().ok().cloned();
        Err(())
    });
    token
}

/// Returns the closest previous sibling that is an element.
fn previous_element_sibling(document: &Document, node: NodeId) -> Option<NodeId> {
    let mut current = document.node(node).and_then(Node::previous_sibling);
    while let Some(sibling) = current {
        if matches!(
            document.node(sibling).map(Node::data),
            Some(NodeData::Element(_))
        ) {
            return Some(sibling);
        }
        current = document.node(sibling).and_then(Node::previous_sibling);
    }
    None
}

/// A quick lookup key derived from a selector's rightmost compound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SelectorKey<'a> {
    Id(&'a str),
    Class(&'a str),
    Tag(&'a str),
    Universal,
}

/// A selector list as the DOM takes it, for `querySelector`, `matches`
/// and `closest`.
///
/// The engine's selectors cover what its stylesheets need: a pseudo-class
/// or pseudo-element it does not know is parsed as never matching, which
/// keeps a stylesheet usable but would make a query answer wrongly. Such a
/// list is refused instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectorList(Vec<Selector>);

/// Why [`SelectorList::parse`] refused a selector list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectorError {
    /// The text does not parse as the engine's selectors, or uses a
    /// pseudo-class the engine does not match: the list may be valid CSS,
    /// so the DOM cannot report a syntax error for it.
    Unsupported,
}

impl SelectorList {
    /// Parses a comma-separated selector list.
    pub fn parse(text: &str) -> Result<Self, SelectorError> {
        let mut parser = Parser::new(text);
        let list = parser
            .parse_entirely(Selector::parse_list)
            .map_err(|_| SelectorError::Unsupported)?;
        if list.iter().all(Selector::is_exact) {
            Ok(Self(list))
        } else {
            Err(SelectorError::Unsupported)
        }
    }

    /// Whether `node`, an element, matches one of the selectors.
    ///
    /// State pseudo-classes are evaluated with no interaction state, so
    /// `:hover`, `:focus` and `:active` do not match here.
    pub fn matches(&self, document: &Document, node: NodeId) -> bool {
        self.matches_with_state(document, node, &InteractionState::default())
    }

    /// Whether `node` matches one of the selectors for the given UI state.
    pub fn matches_with_state(
        &self,
        document: &Document,
        node: NodeId,
        state: &InteractionState,
    ) -> bool {
        self.0
            .iter()
            .any(|selector| selector.matches_with_state(document, node, state))
    }
}

impl CompoundSelector {
    fn uses_interaction_state(&self) -> bool {
        self.pseudo_classes
            .iter()
            .any(PseudoClass::uses_interaction_state)
    }

    fn is_exact(&self) -> bool {
        // Pseudo-elements have no DOM node, so DOM query APIs must refuse a
        // selector that targets one instead of returning the origin element.
        self.pseudo_element.is_none() && self.pseudo_classes.iter().all(PseudoClass::is_exact)
    }
}

impl PseudoClass {
    /// Whether it matches as CSS says rather than never.
    fn is_exact(&self) -> bool {
        match self {
            Self::Never => false,
            Self::Not(inner) => inner.is_exact(),
            Self::Is(selectors) | Self::Where(selectors) => {
                selectors.iter().all(Selector::is_exact)
            }
            Self::Has(selectors) => selectors
                .iter()
                .all(|relative| relative.selector.is_exact()),
            _ => true,
        }
    }
}

/// What a colon-introduced token parsed to.
enum PseudoTarget {
    Class(PseudoClass),
    Element(PseudoElement),
}

impl Selector {
    pub(crate) fn uses_interaction_state(&self) -> bool {
        self.compounds
            .iter()
            .any(CompoundSelector::uses_interaction_state)
    }

    fn is_exact(&self) -> bool {
        self.compounds.iter().all(CompoundSelector::is_exact)
    }

    /// Parses a comma-separated selector list.
    pub(crate) fn parse_list(input: &mut Parser<'_>) -> Result<Vec<Self>, ParseError<()>> {
        input.parse_comma_separated(|input| Self::parse(input))
    }

    /// Parses a forgiving selector list, as used by `:is()` and `:where()`.
    ///
    /// Invalid entries are skipped instead of rejecting the whole list, matching
    /// the forgiving-list behaviour of those pseudo-classes.
    fn parse_forgiving_list(input: &mut Parser<'_>) -> Result<Vec<Self>, ParseError<()>> {
        let mut selectors = Vec::new();
        loop {
            input.skip_whitespace();
            if input.is_exhausted() {
                break;
            }
            match input.try_parse(|input| Self::parse(input)) {
                Ok(selector) => {
                    input.skip_whitespace();
                    if input.is_exhausted() {
                        selectors.push(selector);
                        break;
                    }
                    if input
                        .try_parse(|input| -> Result<(), ParseError<()>> {
                            input.expect_comma()?;
                            Ok(())
                        })
                        .is_ok()
                    {
                        selectors.push(selector);
                    } else {
                        Self::skip_to_comma(input);
                    }
                }
                Err(_) => Self::skip_to_comma(input),
            }
        }
        Ok(selectors)
    }

    fn skip_to_comma(input: &mut Parser<'_>) {
        while let Ok(token) = input.next_including_whitespace() {
            if matches!(token, Token::Comma) {
                break;
            }
        }
    }

    fn parse(input: &mut Parser<'_>) -> Result<Self, ParseError<()>> {
        input.skip_whitespace();
        let mut compounds = vec![CompoundSelector::parse(input)?];
        let mut combinators = Vec::new();

        loop {
            let had_whitespace = matches!(peek_token(input), Some(Token::WhiteSpace(_)));
            input.skip_whitespace();
            if input.is_exhausted() {
                break;
            }
            if matches!(peek_token(input), Some(Token::Comma)) {
                break;
            }
            let combinator = match peek_token(input) {
                Some(Token::Delim('>')) => Combinator::Child,
                Some(Token::Delim('+')) => Combinator::NextSibling,
                Some(Token::Delim('~')) => Combinator::SubsequentSibling,
                _ if had_whitespace => Combinator::Descendant,
                _ => return Err(ParseError::unexpected_token()),
            };
            if combinator != Combinator::Descendant {
                let _ = input.next_including_whitespace();
            }
            input.skip_whitespace();
            if input.is_exhausted() {
                return Err(ParseError::unexpected_token());
            }
            combinators.push(combinator);
            compounds.push(CompoundSelector::parse(input)?);
        }

        // A pseudo-element can only terminate a selector: it has no DOM node
        // that could be followed by a combinator.
        if compounds
            .iter()
            .take(compounds.len().saturating_sub(1))
            .any(|compound| compound.pseudo_element.is_some())
        {
            return Err(ParseError::unexpected_token());
        }

        let specificity = compounds.iter().fold(0u32, |total, compound| {
            total.saturating_add(compound.specificity())
        });

        Ok(Self {
            compounds: compounds.into_boxed_slice(),
            combinators: combinators.into_boxed_slice(),
            specificity,
        })
    }

    /// Parses a comma-separated list of relative selectors.
    fn parse_relative_list(
        input: &mut Parser<'_>,
    ) -> Result<Vec<RelativeSelector>, ParseError<()>> {
        input.parse_comma_separated(Self::parse_relative)
    }

    fn parse_relative(input: &mut Parser<'_>) -> Result<RelativeSelector, ParseError<()>> {
        input.skip_whitespace();
        let leading = match peek_token(input) {
            Some(Token::Delim('>')) => Combinator::Child,
            Some(Token::Delim('+')) => Combinator::NextSibling,
            Some(Token::Delim('~')) => Combinator::SubsequentSibling,
            _ => Combinator::Descendant,
        };
        if leading != Combinator::Descendant {
            let _ = input.next_including_whitespace();
            input.skip_whitespace();
            if input.is_exhausted() {
                return Err(ParseError::unexpected_token());
            }
        }
        Ok(RelativeSelector {
            leading,
            selector: Self::parse(input)?,
        })
    }

    pub(crate) fn specificity(&self) -> u32 {
        self.specificity
    }

    /// Returns a key for indexing rules by their rightmost compound.
    ///
    /// Any element matched by this selector must match the returned key, so
    /// rules can be skipped without walking their ancestors.
    pub(crate) fn key(&self) -> SelectorKey<'_> {
        let Some(last) = self.compounds.last() else {
            return SelectorKey::Universal;
        };
        if let Some(id) = &last.id {
            SelectorKey::Id(id)
        } else if let Some(class) = last.classes.first() {
            SelectorKey::Class(class)
        } else if let Some(tag) = &last.tag {
            SelectorKey::Tag(tag)
        } else {
            SelectorKey::Universal
        }
    }

    /// Returns whether this selector matches `node` for the given UI state.
    pub(crate) fn matches_with_state(
        &self,
        document: &Document,
        node: NodeId,
        state: &InteractionState,
    ) -> bool {
        self.matches_with(document, node, None, state)
    }

    /// Returns whether this selector matches `pseudo` generated by `node`.
    pub(crate) fn matches_pseudo(
        &self,
        document: &Document,
        node: NodeId,
        pseudo: PseudoElement,
        state: &InteractionState,
    ) -> bool {
        self.matches_with(document, node, Some(pseudo), state)
    }

    /// Returns the pseudo-element this selector targets, if any.
    pub(crate) fn pseudo_element(&self) -> Option<PseudoElement> {
        self.compounds
            .last()
            .and_then(|compound| compound.pseudo_element)
    }

    /// Matches this selector against `node` for a given generated target.
    ///
    /// `None` matches the originating element itself; `Some(pseudo)` matches
    /// only selectors ending in that pseudo-element. Combinators and
    /// pseudo-classes still evaluate against their DOM elements.
    pub(crate) fn matches_with(
        &self,
        document: &Document,
        node: NodeId,
        pseudo: Option<PseudoElement>,
        state: &InteractionState,
    ) -> bool {
        if matches!(pseudo, Some(PseudoElement::Unsupported)) {
            return false;
        }
        let Some(last) = self.compounds.len().checked_sub(1) else {
            return false;
        };
        self.matches_from(document, last, node, pseudo, state)
    }

    /// Matches the compound at `index` and everything to its left.
    fn matches_from(
        &self,
        document: &Document,
        index: usize,
        node: NodeId,
        pseudo: Option<PseudoElement>,
        state: &InteractionState,
    ) -> bool {
        // Only the rightmost compound targets the pseudo-element; the rest of
        // the selector still describes DOM ancestors and siblings.
        let target = if index + 1 == self.compounds.len() {
            pseudo
        } else {
            None
        };
        if !self.compounds[index].matches(document, node, target, state) {
            return false;
        }
        if index == 0 {
            return true;
        }

        match self.combinators[index - 1] {
            Combinator::Child => document
                .node(node)
                .and_then(Node::parent)
                .is_some_and(|parent| {
                    self.matches_from(document, index - 1, parent, pseudo, state)
                }),
            Combinator::NextSibling => {
                previous_element_sibling(document, node).is_some_and(|sibling| {
                    self.matches_from(document, index - 1, sibling, pseudo, state)
                })
            }
            Combinator::SubsequentSibling => {
                let mut current = node;
                while let Some(sibling) = previous_element_sibling(document, current) {
                    if self.matches_from(document, index - 1, sibling, pseudo, state) {
                        return true;
                    }
                    current = sibling;
                }
                false
            }
            Combinator::Descendant => {
                let mut current = node;
                while let Some(parent) = document.node(current).and_then(Node::parent) {
                    if self.matches_from(document, index - 1, parent, pseudo, state) {
                        return true;
                    }
                    current = parent;
                }
                false
            }
        }
    }
}

impl RelativeSelector {
    /// Matches this relative selector against elements connected to `anchor`
    /// through its leading combinator.
    fn matches_anchor(
        &self,
        document: &Document,
        anchor: NodeId,
        state: &InteractionState,
    ) -> bool {
        match self.leading {
            Combinator::Child => self.matches_children(document, anchor, state),
            Combinator::NextSibling => next_element_sibling(document, anchor)
                .is_some_and(|sibling| self.selector.matches_with_state(document, sibling, state)),
            Combinator::SubsequentSibling => {
                let mut current = anchor;
                while let Some(sibling) = next_element_sibling(document, current) {
                    if self.selector.matches_with_state(document, sibling, state) {
                        return true;
                    }
                    current = sibling;
                }
                false
            }
            Combinator::Descendant => self.matches_descendants(document, anchor, state),
        }
    }

    fn matches_children(
        &self,
        document: &Document,
        anchor: NodeId,
        state: &InteractionState,
    ) -> bool {
        document
            .children(anchor)
            .filter(|&child| element_data(document, child).is_some())
            .any(|child| self.selector.matches_with_state(document, child, state))
    }

    fn matches_descendants(
        &self,
        document: &Document,
        anchor: NodeId,
        state: &InteractionState,
    ) -> bool {
        for child in document.children(anchor) {
            if element_data(document, child).is_none() {
                continue;
            }
            if self.selector.matches_with_state(document, child, state)
                || self.matches_descendants(document, child, state)
            {
                return true;
            }
        }
        false
    }
}

/// Returns the next sibling that is an element.
fn next_element_sibling(document: &Document, node: NodeId) -> Option<NodeId> {
    let mut current = document.node(node).and_then(Node::next_sibling);
    while let Some(sibling) = current {
        if element_data(document, sibling).is_some() {
            return Some(sibling);
        }
        current = document.node(sibling).and_then(Node::next_sibling);
    }
    None
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct CompoundSelector {
    tag: Option<Box<str>>,
    id: Option<Box<str>>,
    classes: Box<[Box<str>]>,
    attributes: Box<[AttributeSelector]>,
    pseudo_classes: Box<[PseudoClass]>,
    pseudo_element: Option<PseudoElement>,
}

/// The pseudo-classes understood by the engine.
///
/// Unsupported pseudo-classes are parsed as [`Never`]: they keep the rest of
/// the selector list valid but simply do not match. Pseudo-elements have their
/// own representation in [`CompoundSelector`].
///
/// [`Never`]: PseudoClass::Never
#[derive(Clone, Debug, PartialEq, Eq)]
enum PseudoClass {
    Root,
    Empty,
    FirstChild,
    LastChild,
    OnlyChild,
    FirstOfType,
    LastOfType,
    NthChild(i32, i32),
    NthLastChild(i32, i32),
    NthOfType(i32, i32),
    NthLastOfType(i32, i32),
    Not(Box<CompoundSelector>),
    Is(Vec<Selector>),
    Where(Vec<Selector>),
    Has(Vec<RelativeSelector>),
    Checked,
    Disabled,
    Enabled,
    Hover,
    Focus,
    Active,
    Never,
}

impl PseudoClass {
    fn uses_interaction_state(&self) -> bool {
        match self {
            Self::Hover | Self::Focus | Self::Active => true,
            Self::Not(inner) => inner.uses_interaction_state(),
            Self::Is(selectors) | Self::Where(selectors) => {
                selectors.iter().any(Selector::uses_interaction_state)
            }
            Self::Has(selectors) => selectors
                .iter()
                .any(|r| r.selector.uses_interaction_state()),
            _ => false,
        }
    }

    fn parse_name(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "root" => Self::Root,
            "empty" => Self::Empty,
            "first-child" => Self::FirstChild,
            "last-child" => Self::LastChild,
            "only-child" => Self::OnlyChild,
            "first-of-type" => Self::FirstOfType,
            "last-of-type" => Self::LastOfType,
            "checked" => Self::Checked,
            "disabled" => Self::Disabled,
            "enabled" => Self::Enabled,
            "hover" => Self::Hover,
            "focus" => Self::Focus,
            "active" => Self::Active,
            _ => Self::Never,
        }
    }

    fn specificity(&self) -> u32 {
        match self {
            Self::Not(inner) => inner.specificity(),
            Self::Is(selectors) => selectors
                .iter()
                .map(Selector::specificity)
                .max()
                .unwrap_or(0),
            Self::Has(selectors) => selectors
                .iter()
                .map(|relative| relative.selector.specificity())
                .max()
                .unwrap_or(0),
            Self::Where(_) => 0,
            _ => CLASS_SPECIFICITY,
        }
    }

    fn matches(&self, document: &Document, node: NodeId, state: &InteractionState) -> bool {
        match self {
            Self::Root => document
                .node(node)
                .and_then(Node::parent)
                .and_then(|parent| document.node(parent))
                .is_some_and(|parent| matches!(parent.data(), NodeData::Document)),
            Self::Empty => document.children(node).all(|child| {
                !matches!(
                    document.node(child).map(Node::data),
                    Some(NodeData::Element(_) | NodeData::Text(_))
                )
            }),
            Self::FirstChild => is_child_at_edge(document, node, Edge::First),
            Self::LastChild => is_child_at_edge(document, node, Edge::Last),
            Self::OnlyChild => {
                is_child_at_edge(document, node, Edge::First)
                    && is_child_at_edge(document, node, Edge::Last)
            }
            Self::FirstOfType => is_type_at_edge(document, node, Edge::First),
            Self::LastOfType => is_type_at_edge(document, node, Edge::Last),
            Self::NthChild(a, b) => {
                nth_matches(*a, *b, sibling_position(document, node, false, false))
            }
            Self::NthLastChild(a, b) => {
                nth_matches(*a, *b, sibling_position(document, node, false, true))
            }
            Self::NthOfType(a, b) => {
                nth_matches(*a, *b, sibling_position(document, node, true, false))
            }
            Self::NthLastOfType(a, b) => {
                nth_matches(*a, *b, sibling_position(document, node, true, true))
            }
            Self::Not(inner) => !inner.matches(document, node, None, state),
            Self::Is(selectors) | Self::Where(selectors) => selectors
                .iter()
                .any(|selector| selector.matches_with_state(document, node, state)),
            Self::Has(selectors) => selectors
                .iter()
                .any(|relative| relative.matches_anchor(document, node, state)),
            Self::Checked => is_checked(document, node),
            Self::Disabled => is_disabled(document, node),
            Self::Enabled => is_enabled(document, node),
            Self::Hover => state_contains_ancestor(document, state.hovered, node),
            Self::Focus => state.focused == Some(node),
            Self::Active => state_contains_ancestor(document, state.active, node),
            Self::Never => false,
        }
    }
}

/// Whether `node` is `target` or one of its ancestors.
///
/// CSS treats ancestors of a hovered or activated element as also matching;
/// walking the DOM here keeps the stored state to a single node per kind.
fn state_contains_ancestor(document: &Document, target: Option<NodeId>, node: NodeId) -> bool {
    let Some(mut current) = target else {
        return false;
    };
    loop {
        if current == node {
            return true;
        }
        let Some(parent) = document.node(current).and_then(Node::parent) else {
            return false;
        };
        current = parent;
    }
}

/// Returns the 1-based position of `node` among its element siblings, optionally
/// restricted to siblings of the same type and counted from the end.
fn sibling_position(
    document: &Document,
    node: NodeId,
    of_type: bool,
    from_end: bool,
) -> Option<i32> {
    let element = element_data(document, node)?;
    let parent = document.node(node).and_then(Node::parent)?;
    let mut total = 0;
    let mut position = None;
    for child in document.children(parent) {
        let Some(candidate) = element_data(document, child) else {
            continue;
        };
        if of_type
            && !(candidate.name().eq_ignore_ascii_case(element.name())
                && candidate.namespace() == element.namespace())
        {
            continue;
        }
        total += 1;
        if child == node {
            position = Some(total);
        }
    }
    let position = position?;
    Some(if from_end {
        total - position + 1
    } else {
        position
    })
}

/// Returns whether `index` equals `a * n + b` for some `n >= 0`.
fn nth_matches(a: i32, b: i32, index: Option<i32>) -> bool {
    let Some(index) = index else {
        return false;
    };
    if a == 0 {
        return index == b;
    }
    let difference = index - b;
    difference % a == 0 && difference / a >= 0
}

#[derive(Clone, Copy)]
enum Edge {
    First,
    Last,
}

fn element_data(document: &Document, node: NodeId) -> Option<&nav_dom::Element> {
    match document.node(node).map(Node::data) {
        Some(NodeData::Element(element)) => Some(element),
        _ => None,
    }
}

fn is_child_at_edge(document: &Document, node: NodeId, edge: Edge) -> bool {
    let Some(parent) = document.node(node).and_then(Node::parent) else {
        return false;
    };
    match edge {
        Edge::First => document
            .children(parent)
            .find(|&child| element_data(document, child).is_some())
            .is_some_and(|child| child == node),
        Edge::Last => document
            .children(parent)
            .filter(|&child| element_data(document, child).is_some())
            .last()
            .is_some_and(|child| child == node),
    }
}

fn is_checked(document: &Document, node: NodeId) -> bool {
    let Some(element) = element_data(document, node) else {
        return false;
    };
    if !element.name().eq_ignore_ascii_case("input") {
        // <option selected> is common, but checkbox/radio are the main case.
        return element.name().eq_ignore_ascii_case("option")
            && element.attribute("selected").is_some();
    }
    let kind = element
        .attribute("type")
        .unwrap_or("text")
        .trim()
        .to_ascii_lowercase();
    matches!(kind.as_str(), "checkbox" | "radio") && element.attribute("checked").is_some()
}

fn is_disabled(document: &Document, node: NodeId) -> bool {
    let Some(element) = element_data(document, node) else {
        return false;
    };
    if element.attribute("disabled").is_some() {
        return true;
    }
    let name = element.name().to_ascii_lowercase();
    if !matches!(
        name.as_str(),
        "input" | "select" | "textarea" | "button" | "option" | "optgroup"
    ) {
        return false;
    }
    // fieldset disabled propagates to descendant form controls (simplified).
    let mut current = document.node(node).and_then(Node::parent);
    while let Some(id) = current {
        if let Some(ancestor) = element_data(document, id) {
            if ancestor.name().eq_ignore_ascii_case("fieldset")
                && ancestor.attribute("disabled").is_some()
            {
                return true;
            }
            if ancestor.name().eq_ignore_ascii_case("form") {
                break;
            }
        }
        current = document.node(id).and_then(Node::parent);
    }
    false
}

fn is_enabled(document: &Document, node: NodeId) -> bool {
    let Some(element) = element_data(document, node) else {
        return false;
    };
    let name = element.name().to_ascii_lowercase();
    if !matches!(
        name.as_str(),
        "input" | "select" | "textarea" | "button" | "option" | "optgroup"
    ) {
        return false;
    }
    !is_disabled(document, node)
}

fn is_type_at_edge(document: &Document, node: NodeId, edge: Edge) -> bool {
    let Some(element) = element_data(document, node) else {
        return false;
    };
    let Some(parent) = document.node(node).and_then(Node::parent) else {
        return false;
    };
    let same_type = |child: NodeId| {
        element_data(document, child).is_some_and(|candidate| {
            candidate.name().eq_ignore_ascii_case(element.name())
                && candidate.namespace() == element.namespace()
        })
    };
    match edge {
        Edge::First => document
            .children(parent)
            .find(|&child| same_type(child))
            .is_some_and(|child| child == node),
        Edge::Last => document
            .children(parent)
            .filter(|&child| same_type(child))
            .last()
            .is_some_and(|child| child == node),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AttributeSelector {
    name: Box<str>,
    value: Option<Box<str>>,
}

impl AttributeSelector {
    fn parse(input: &mut Parser<'_>) -> Result<Self, ParseError<()>> {
        input.parse_nested_block(|input| {
            let name = input.expect_ident()?.as_ref().into();
            input.skip_whitespace();

            if input.is_exhausted() {
                return Ok(Self { name, value: None });
            }

            input.expect_delim('=')?;
            input.skip_whitespace();

            let value = match input.next()? {
                Token::Ident(value) | Token::QuotedString(value) => value.as_ref().into(),
                _ => return Err(ParseError::unexpected_token()),
            };
            input.skip_whitespace();
            input.expect_exhausted()?;

            Ok(Self {
                name,
                value: Some(value),
            })
        })
    }

    fn matches(&self, element: &nav_dom::Element) -> bool {
        let Some(attribute) = element
            .attributes()
            .iter()
            .find(|attribute| {
                attribute.namespace().is_empty()
                    && attribute.name().eq_ignore_ascii_case(&self.name)
            })
            .map(|attribute| attribute.value())
        else {
            return false;
        };

        self.value
            .as_deref()
            .is_none_or(|expected| attribute == expected)
    }
}

impl CompoundSelector {
    fn parse(input: &mut Parser<'_>) -> Result<Self, ParseError<()>> {
        #[derive(Default)]
        struct Builder {
            tag: Option<Box<str>>,
            id: Option<Box<str>>,
            classes: Vec<Box<str>>,
            attributes: Vec<AttributeSelector>,
            pseudo_classes: Vec<PseudoClass>,
            pseudo_element: Option<PseudoElement>,
        }

        let mut compound = Builder::default();
        let mut seen = false;

        loop {
            match peek_token(input) {
                Some(Token::WhiteSpace(_))
                | Some(Token::Delim('>' | '+' | '~'))
                | Some(Token::Comma)
                | None => break,
                _ => {}
            }
            match input.next_including_whitespace() {
                Ok(Token::Ident(name)) if !seen => {
                    compound.tag = Some(name.as_ref().into());
                    seen = true;
                }
                Ok(Token::Delim('*')) if !seen => {
                    seen = true;
                }
                Ok(Token::IDHash(id)) => {
                    compound.id = Some(id.as_ref().into());
                    seen = true;
                }
                Ok(Token::Delim('.')) => {
                    match input.next_including_whitespace() {
                        Ok(Token::Ident(name)) => compound.classes.push(name.as_ref().into()),
                        _ => return Err(ParseError::unexpected_token()),
                    }
                    seen = true;
                }
                Ok(Token::SquareBracketBlock) => {
                    compound.attributes.push(AttributeSelector::parse(input)?);
                    seen = true;
                }
                Ok(Token::Colon) => {
                    match Self::parse_pseudo_target(input)? {
                        PseudoTarget::Class(pseudo) => compound.pseudo_classes.push(pseudo),
                        PseudoTarget::Element(pseudo) => {
                            if compound.pseudo_element.is_none() {
                                compound.pseudo_element = Some(pseudo);
                            }
                        }
                    }
                    seen = true;
                }
                Ok(_) => return Err(ParseError::unexpected_token()),
                Err(_) => break,
            }
        }

        if !seen {
            return Err(ParseError::unexpected_token());
        }

        Ok(Self {
            tag: compound.tag,
            id: compound.id,
            classes: compound.classes.into_boxed_slice(),
            attributes: compound.attributes.into_boxed_slice(),
            pseudo_classes: compound.pseudo_classes.into_boxed_slice(),
            pseudo_element: compound.pseudo_element,
        })
    }

    /// Parses what follows the first colon of a pseudo-class or
    /// pseudo-element. A second colon introduces a pseudo-element; the legacy
    /// single-colon form is accepted for `before` and `after` only.
    fn parse_pseudo_target(input: &mut Parser<'_>) -> Result<PseudoTarget, ParseError<()>> {
        if matches!(peek_token(input), Some(Token::Colon)) {
            let _ = input.next_including_whitespace()?;
            return match input.next_including_whitespace()? {
                Token::Ident(name) => Ok(PseudoTarget::Element(PseudoElement::from_name(
                    name.as_ref(),
                ))),
                Token::Function(_) => {
                    // Unknown functional pseudo-element: consume its block so
                    // the rest of the selector stays in sync, but never match.
                    input.parse_nested_block(|input| {
                        while input.next().is_ok() {}
                        Ok::<(), ParseError<()>>(())
                    })?;
                    Ok(PseudoTarget::Element(PseudoElement::Unsupported))
                }
                _ => Err(ParseError::unexpected_token()),
            };
        }

        if let Some(Token::Ident(name)) = peek_token(input) {
            let pseudo = PseudoElement::from_name(name.as_ref());
            if pseudo != PseudoElement::Unsupported {
                let _ = input.next_including_whitespace()?;
                return Ok(PseudoTarget::Element(pseudo));
            }
        }

        Ok(PseudoTarget::Class(Self::parse_pseudo_class(input)?))
    }

    fn parse_pseudo_class(input: &mut Parser<'_>) -> Result<PseudoClass, ParseError<()>> {
        match input.next_including_whitespace()? {
            Token::Ident(name) => Ok(PseudoClass::parse_name(name)),
            Token::Function(name) if name.eq_ignore_ascii_case("not") => {
                let inner = input.parse_nested_block(|input| {
                    let compound = CompoundSelector::parse(input)?;
                    input.skip_whitespace();
                    input.expect_exhausted()?;
                    Ok(compound)
                })?;
                Ok(PseudoClass::Not(Box::new(inner)))
            }
            Token::Function(name)
                if name.eq_ignore_ascii_case("is") || name.eq_ignore_ascii_case("where") =>
            {
                let is_where = name.eq_ignore_ascii_case("where");
                let selectors = input.parse_nested_block(Selector::parse_forgiving_list)?;
                Ok(if is_where {
                    PseudoClass::Where(selectors)
                } else {
                    PseudoClass::Is(selectors)
                })
            }
            Token::Function(name) if name.eq_ignore_ascii_case("has") => {
                let selectors = input.parse_nested_block(Selector::parse_relative_list)?;
                Ok(PseudoClass::Has(selectors))
            }
            Token::Function(name) => {
                let name = name.to_ascii_lowercase();
                let is_nth = matches!(
                    name.as_str(),
                    "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type"
                );
                if !is_nth {
                    // Unknown functional pseudo-class: let the parser skip it.
                    return Ok(PseudoClass::Never);
                }
                let (a, b) = input.parse_nested_block(|input| {
                    let (a, b) = parse_nth(input)?;
                    input.expect_exhausted()?;
                    Ok((a, b))
                })?;
                Ok(match name.as_str() {
                    "nth-child" => PseudoClass::NthChild(a, b),
                    "nth-last-child" => PseudoClass::NthLastChild(a, b),
                    "nth-of-type" => PseudoClass::NthOfType(a, b),
                    _ => PseudoClass::NthLastOfType(a, b),
                })
            }
            _ => Err(ParseError::unexpected_token()),
        }
    }

    fn specificity(&self) -> u32 {
        let mut specificity = 0;
        if self.tag.is_some() {
            specificity += TYPE_SPECIFICITY;
        }
        if self.pseudo_element.is_some() {
            specificity += TYPE_SPECIFICITY;
        }
        if self.id.is_some() {
            specificity += ID_SPECIFICITY;
        }
        for pseudo in &self.pseudo_classes {
            specificity = specificity.saturating_add(pseudo.specificity());
        }
        let class_like = self.classes.len().saturating_add(self.attributes.len());
        specificity.saturating_add(
            CLASS_SPECIFICITY.saturating_mul(u32::try_from(class_like).unwrap_or(u32::MAX)),
        )
    }

    fn matches(
        &self,
        document: &Document,
        node: NodeId,
        pseudo: Option<PseudoElement>,
        state: &InteractionState,
    ) -> bool {
        if matches!(pseudo, Some(PseudoElement::Unsupported)) || self.pseudo_element != pseudo {
            return false;
        }
        let Some(NodeData::Element(element)) = document.node(node).map(Node::data) else {
            return false;
        };
        if element.namespace() != HTML_NAMESPACE {
            return false;
        }

        if let Some(tag) = &self.tag
            && !element.name().eq_ignore_ascii_case(tag)
        {
            return false;
        }

        if let Some(id) = &self.id
            && element.attribute("id") != Some(id.as_ref())
        {
            return false;
        }

        for class in &self.classes {
            let has_class = element.attribute("class").is_some_and(|value| {
                value
                    .split_ascii_whitespace()
                    .any(|candidate| candidate == class.as_ref())
            });
            if !has_class {
                return false;
            }
        }

        for attribute in &self.attributes {
            if !attribute.matches(element) {
                return false;
            }
        }

        for pseudo in &self.pseudo_classes {
            if !pseudo.matches(document, node, state) {
                return false;
            }
        }

        true
    }
}
