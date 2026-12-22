// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::sync::Arc;

use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, Token,
};

use super::*;

pub(super) struct DeclarationBlockParser;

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

pub(super) fn parse_declaration(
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
    } else if name.eq_ignore_ascii_case("border-collapse") {
        vec![Declaration::BorderCollapse(parse_border_collapse(input)?)]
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

fn parse_border_collapse(
    input: &mut Parser<'_>,
) -> Result<crate::style::BorderCollapse, ParseError<()>> {
    match input.expect_ident()?.to_ascii_lowercase().as_str() {
        "separate" => Ok(crate::style::BorderCollapse::Separate),
        "collapse" => Ok(crate::style::BorderCollapse::Collapse),
        _ => Err(ParseError::unexpected_token()),
    }
}
