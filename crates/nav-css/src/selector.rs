// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use cssparser::{ParseError, Parser, Token};
use nav_dom::{Document, HTML_NAMESPACE, Node, NodeData, NodeId};

const ID_SPECIFICITY: u32 = 1 << 20;
const CLASS_SPECIFICITY: u32 = 1 << 10;
const TYPE_SPECIFICITY: u32 = 1;

/// Specificity given to declarations in a `style` attribute.
pub(crate) const INLINE_SPECIFICITY: u32 = u32::MAX;

/// A selector composed only of descendant combinators.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Selector {
    compounds: Vec<CompoundSelector>,
    specificity: u32,
}

/// A quick lookup key derived from a selector's rightmost compound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SelectorKey<'a> {
    Id(&'a str),
    Class(&'a str),
    Tag(&'a str),
    Universal,
}

impl Selector {
    /// Parses a comma-separated selector list.
    pub(crate) fn parse_list(input: &mut Parser<'_>) -> Result<Vec<Self>, ParseError<()>> {
        input.parse_comma_separated(|input| Self::parse(input))
    }

    fn parse(input: &mut Parser<'_>) -> Result<Self, ParseError<()>> {
        let mut compounds = Vec::new();

        loop {
            input.skip_whitespace();
            if input.is_exhausted() {
                break;
            }
            compounds.push(CompoundSelector::parse(input)?);
        }

        if compounds.is_empty() {
            return Err(ParseError::unexpected_token());
        }

        let specificity = compounds.iter().fold(0u32, |total, compound| {
            total.saturating_add(compound.specificity())
        });

        Ok(Self {
            compounds,
            specificity,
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

    /// Returns whether this selector matches `node`.
    pub(crate) fn matches(&self, document: &Document, node: NodeId) -> bool {
        let Some((last, ancestors)) = self.compounds.split_last() else {
            return false;
        };
        if !last.matches(document, node) {
            return false;
        }

        let mut current = node;
        for compound in ancestors.iter().rev() {
            loop {
                let Some(parent) = document.node(current).and_then(Node::parent) else {
                    return false;
                };
                current = parent;
                if compound.matches(document, current) {
                    break;
                }
            }
        }

        true
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct CompoundSelector {
    tag: Option<Box<str>>,
    id: Option<Box<str>>,
    classes: Vec<Box<str>>,
    attributes: Vec<AttributeSelector>,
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
        let mut compound = Self::default();
        let mut seen = false;

        loop {
            match input.next_including_whitespace() {
                Ok(Token::WhiteSpace(_)) => break,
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
                Ok(_) => return Err(ParseError::unexpected_token()),
                Err(_) => break,
            }
        }

        if !seen {
            return Err(ParseError::unexpected_token());
        }

        Ok(compound)
    }

    fn specificity(&self) -> u32 {
        let mut specificity = 0;
        if self.tag.is_some() {
            specificity += TYPE_SPECIFICITY;
        }
        if self.id.is_some() {
            specificity += ID_SPECIFICITY;
        }
        let class_like = self.classes.len().saturating_add(self.attributes.len());
        specificity.saturating_add(
            CLASS_SPECIFICITY.saturating_mul(u32::try_from(class_like).unwrap_or(u32::MAX)),
        )
    }

    fn matches(&self, document: &Document, node: NodeId) -> bool {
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

        true
    }
}
