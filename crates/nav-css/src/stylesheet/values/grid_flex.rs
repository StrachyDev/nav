// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use cssparser::{ParseError, Parser, Token};

use crate::style::{
    AlignItems, AlignSelf, BackgroundImage, BackgroundPosition, BackgroundRepeat, BackgroundSize,
    BorderColors, BorderRadius, BorderStyle, BorderStyles, BoxShadow, BoxSizing, CalcLength, Clear,
    Color, Content, ContentAtom, CounterChange, CounterStyle, Declaration, Dimension, Display,
    Edges, FlexDirection, FlexWrap, FloatSide, FontSizeSpec, FontStyle, FontWeight,
    GenericFontFamily, GradientDirection, GradientStop, GridAutoFlow, GridPlacement,
    JustifyContent, LetterSpacingSpec, LineHeightSpec, LinearGradient, MarginValue, Margins,
    MathOp, MaxHeight, MinHeight, ObjectFit, Overflow, OverflowWrap, Padding, Position,
    ScrollSnapAlign, ScrollSnapType, Side, TextAlign, TextDecoration, TextTransform, TrackBreadth,
    TrackSize, VerticalAlign, WhiteSpace, apply_math,
};

use super::super::split_important;
use super::*;

pub(in crate::stylesheet) fn parse_flex_direction(
    input: &mut Parser<'_>,
) -> Result<FlexDirection, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "row" => Ok(FlexDirection::Row),
        "row-reverse" => Ok(FlexDirection::RowReverse),
        "column" => Ok(FlexDirection::Column),
        "column-reverse" => Ok(FlexDirection::ColumnReverse),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_flex_wrap(
    input: &mut Parser<'_>,
) -> Result<FlexWrap, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "nowrap" => Ok(FlexWrap::NoWrap),
        "wrap" => Ok(FlexWrap::Wrap),
        "wrap-reverse" => Ok(FlexWrap::WrapReverse),
        _ => Err(ParseError::unexpected_token()),
    }
}

/// The maximum number of explicit grid tracks kept in one direction.
const MAX_GRID_TRACKS: usize = 64;

/// Parses the `grid-template` shorthand into rows, columns and named areas.
///
/// The `<rows> / <columns>` form is supported; quoted strings in the rows
/// part become a `grid-template-areas` value. This is the form used by site
/// shells such as Wikipedia's Vector skin.
pub(in crate::stylesheet) fn parse_grid_template_shorthand(
    input: &mut Parser<'_>,
) -> Result<Vec<Declaration>, ParseError<()>> {
    let start = input.position();
    // Both halves are parsed from the slice, so drain the original parser.
    while input.next().is_ok() {}
    let value = input.slice_from(start);

    if value.trim().eq_ignore_ascii_case("none") {
        return Ok(vec![
            Declaration::GridTemplateRows(Vec::new()),
            Declaration::GridTemplateColumns(Vec::new()),
            Declaration::GridTemplateAreas(Vec::new()),
        ]);
    }

    let slash = find_grid_template_slash(value).ok_or_else(ParseError::unexpected_token)?;
    let (rows_part, columns_part) = value.split_at(slash);
    let columns_part = &columns_part[1..];

    let mut rows_parser = Parser::new(rows_part);
    let mut areas = Vec::new();
    let mut rows = Vec::new();
    while !rows_parser.is_exhausted() {
        if let Ok(row) = rows_parser.try_parse(|parser| {
            let Token::QuotedString(name) = parser.next()? else {
                return Err(ParseError::<()>::unexpected_token());
            };
            Ok(parse_grid_area_row(name.as_ref()))
        }) {
            areas.push(row);
            continue;
        }
        // Line names like `[header]` can appear in `grid-template`; ignore them
        // for now and keep parsing the track size that follows.
        if rows_parser
            .try_parse(|parser| {
                parser.expect_square_bracket_block()?;
                parser.parse_nested_block::<_, (), ParseError<()>>(|nested| {
                    while nested.next().is_ok() {}
                    Ok(())
                })
            })
            .is_ok()
        {
            continue;
        }
        rows.push(parse_grid_track_size(&mut rows_parser)?);
    }
    rows_parser.expect_exhausted()?;

    let mut columns_parser = Parser::new(columns_part);
    let columns = parse_grid_template(&mut columns_parser)?;

    if areas
        .first()
        .is_some_and(|first| areas.iter().any(|row| row.len() != first.len()))
    {
        return Err(ParseError::unexpected_token());
    }

    Ok(vec![
        Declaration::GridTemplateRows(rows),
        Declaration::GridTemplateColumns(columns),
        Declaration::GridTemplateAreas(areas),
    ])
}

/// Locates the `/` separating the two halves of a `grid-template` value,
/// ignoring slashes inside strings and functions such as `minmax()`.
pub(in crate::stylesheet) fn find_grid_template_slash(value: &str) -> Option<usize> {
    let mut quote = None;
    let mut depth = 0_u32;
    let mut escaped = false;
    for (index, byte) in value.bytes().enumerate() {
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == delimiter {
                quote = None;
            }
            continue;
        }
        match byte {
            b'\'' | b'"' => quote = Some(byte),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'/' if depth == 0 => return Some(index),
            _ => {}
        }
    }
    None
}

/// Parses one quoted row of `grid-template-areas`.
pub(in crate::stylesheet) fn parse_grid_area_row(name: &str) -> Vec<Box<str>> {
    name.split_ascii_whitespace()
        .map(|cell| {
            if cell.bytes().all(|byte| byte == b'.') {
                Box::<str>::from("")
            } else {
                Box::<str>::from(cell)
            }
        })
        .collect()
}

/// Parses `grid-template-columns` and `grid-template-rows`.
pub(in crate::stylesheet) fn parse_grid_template(
    input: &mut Parser<'_>,
) -> Result<Vec<TrackSize>, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("none"))
        .is_ok()
    {
        return Ok(Vec::new());
    }
    let mut tracks = Vec::new();
    parse_grid_track_list(input, &mut tracks)?;
    input.expect_exhausted()?;
    Ok(tracks)
}

pub(in crate::stylesheet) fn parse_grid_track_list(
    input: &mut Parser<'_>,
    tracks: &mut Vec<TrackSize>,
) -> Result<(), ParseError<()>> {
    while !input.is_exhausted() {
        if input
            .try_parse(|input| input.expect_function_matching("repeat"))
            .is_ok()
        {
            let (count, auto_fit, repeated) = input.parse_nested_block(|input| {
                let (count, auto_fit) = match input.next()? {
                    Token::Number {
                        int_value: Some(count),
                        ..
                    } if *count >= 1 => (Some(*count as usize), false),
                    Token::Ident(name) if name.eq_ignore_ascii_case("auto-fill") => (None, false),
                    Token::Ident(name) if name.eq_ignore_ascii_case("auto-fit") => (None, true),
                    _ => return Err(ParseError::unexpected_token()),
                };
                input.expect_comma()?;
                let mut repeated = Vec::new();
                parse_grid_track_list(input, &mut repeated)?;
                if repeated.is_empty() {
                    return Err(ParseError::unexpected_token());
                }
                Ok((count, auto_fit, repeated))
            })?;
            if repeated
                .iter()
                .any(|track| matches!(track, TrackSize::Repeat { .. }))
            {
                return Err(ParseError::unexpected_token());
            }
            match count {
                Some(count) => {
                    let added = count
                        .checked_mul(repeated.len())
                        .filter(|added| added + tracks.len() <= MAX_GRID_TRACKS)
                        .ok_or_else(ParseError::unexpected_token)?;
                    tracks.reserve(added);
                    for _ in 0..count {
                        tracks.extend(repeated.iter().cloned());
                    }
                }
                None => {
                    if tracks
                        .iter()
                        .any(|track| matches!(track, TrackSize::Repeat { .. }))
                        || tracks.len() >= MAX_GRID_TRACKS
                    {
                        return Err(ParseError::unexpected_token());
                    }
                    tracks.push(TrackSize::Repeat {
                        auto_fit,
                        tracks: repeated,
                    });
                }
            }
        } else {
            if tracks.len() == MAX_GRID_TRACKS {
                return Err(ParseError::unexpected_token());
            }
            tracks.push(parse_grid_track_size(input)?);
        }
    }
    Ok(())
}

pub(in crate::stylesheet) fn parse_grid_track_size(
    input: &mut Parser<'_>,
) -> Result<TrackSize, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_function_matching("minmax"))
        .is_ok()
    {
        return input.parse_nested_block(|input| {
            let min = parse_grid_track_breadth(input)?;
            if matches!(min, TrackBreadth::Fr(_)) {
                return Err(ParseError::unexpected_token());
            }
            input.expect_comma()?;
            let max = parse_grid_track_breadth(input)?;
            input.expect_exhausted()?;
            // Preserve minmax() so fixed maxima (e.g. minmax(0, 59.25rem))
            // can shrink below their max when the container is smaller.
            Ok(TrackSize::MinMax { min, max })
        });
    }
    if input
        .try_parse(|input| input.expect_function_matching("fit-content"))
        .is_ok()
    {
        return input.parse_nested_block(|input| {
            let max = parse_grid_track_breadth(input)?;
            if matches!(max, TrackBreadth::Fr(_)) {
                return Err(ParseError::unexpected_token());
            }
            input.expect_exhausted()?;
            Ok(TrackSize::MinMax {
                min: TrackBreadth::Auto,
                max,
            })
        });
    }
    Ok(parse_grid_track_breadth(input)?.into_track_size())
}

pub(in crate::stylesheet) fn parse_grid_track_breadth(
    input: &mut Parser<'_>,
) -> Result<TrackBreadth, ParseError<()>> {
    if let Ok(value) = input.try_parse(parse_math) {
        return Ok(TrackBreadth::Length(value.into_dimension()?));
    }
    match input.next()? {
        Token::Number { value, .. } if *value == 0.0 => Ok(TrackBreadth::Px(0.0)),
        Token::Percentage { unit_value, .. } if *unit_value >= 0.0 => {
            Ok(TrackBreadth::Percent(unit_value * 100.0))
        }
        Token::Dimension { value, unit, .. } if value.is_finite() && *value >= 0.0 => {
            if unit.eq_ignore_ascii_case("px") {
                Ok(TrackBreadth::Px(*value))
            } else if unit.eq_ignore_ascii_case("fr") {
                Ok(TrackBreadth::Fr(*value))
            } else if unit.eq_ignore_ascii_case("rem") {
                // Declarations containing `rem` are resolved to pixels before
                // this parser sees them.
                Ok(TrackBreadth::Px(*value))
            } else {
                Err(ParseError::unexpected_token())
            }
        }
        Token::Ident(name)
            if name.eq_ignore_ascii_case("auto")
                || name.eq_ignore_ascii_case("min-content")
                || name.eq_ignore_ascii_case("max-content") =>
        {
            Ok(TrackBreadth::Auto)
        }
        _ => Err(ParseError::unexpected_token()),
    }
}

#[derive(Clone, Copy)]
pub(in crate::stylesheet) enum GridLine {
    Auto,
    Line(i32),
    Span(u16),
}

impl GridLine {
    fn parse(input: &mut Parser<'_>) -> Result<Self, ParseError<()>> {
        if input
            .try_parse(|input| input.expect_ident_matching("auto"))
            .is_ok()
        {
            return Ok(Self::Auto);
        }
        if input
            .try_parse(|input| input.expect_ident_matching("span"))
            .is_ok()
        {
            let span = input.expect_integer()?;
            return if (1..=MAX_GRID_TRACKS as i32).contains(&span) {
                Ok(Self::Span(span as u16))
            } else {
                Err(ParseError::unexpected_token())
            };
        }
        let line = input.expect_integer()?;
        if line != 0 && line.unsigned_abs() <= MAX_GRID_TRACKS as u32 {
            Ok(Self::Line(line))
        } else {
            Err(ParseError::unexpected_token())
        }
    }
}

/// Combines an optional start and end line into one axis placement.
pub(in crate::stylesheet) fn placement_from_lines(
    first: Option<GridLine>,
    second: Option<GridLine>,
) -> GridPlacement {
    let Some(first) = first else {
        return GridPlacement::AUTO;
    };
    let Some(second) = second else {
        return match first {
            GridLine::Auto => GridPlacement::AUTO,
            GridLine::Line(line) => GridPlacement {
                start: Some(line),
                end: None,
                span: 1,
            },
            GridLine::Span(span) => GridPlacement {
                start: None,
                end: None,
                span,
            },
        };
    };

    match (first, second) {
        (GridLine::Line(start), GridLine::Line(end)) => GridPlacement {
            start: Some(start),
            end: Some(end),
            span: 1,
        },
        (GridLine::Line(start), GridLine::Span(span)) => GridPlacement {
            start: Some(start),
            end: None,
            span,
        },
        (GridLine::Span(span), GridLine::Line(end)) => GridPlacement {
            start: None,
            end: Some(end),
            span,
        },
        (GridLine::Line(start), GridLine::Auto) => GridPlacement {
            start: Some(start),
            end: None,
            span: 1,
        },
        (GridLine::Auto, GridLine::Line(end)) => GridPlacement {
            start: None,
            end: Some(end),
            span: 1,
        },
        (GridLine::Auto, GridLine::Span(span)) | (GridLine::Span(span), GridLine::Auto) => {
            GridPlacement {
                start: None,
                end: None,
                span,
            }
        }
        (GridLine::Auto, GridLine::Auto) => GridPlacement::AUTO,
        // Two spans describe no definite line; treat the declaration as invalid.
        (GridLine::Span(_), GridLine::Span(_)) => GridPlacement::AUTO,
    }
}

/// Parses `grid-column` and `grid-row`.
///
/// Accepts `auto`, a line number (negative lines count from the end),
/// `span <positive integer>`, and a `start / end` pair mixing those forms.
/// `1 / -1` spans every explicit track.
pub(in crate::stylesheet) fn parse_grid_placement(
    input: &mut Parser<'_>,
) -> Result<GridPlacement, ParseError<()>> {
    let first = GridLine::parse(input)?;
    let second = if input.try_parse(|input| input.expect_delim('/')).is_ok() {
        Some(GridLine::parse(input)?)
    } else {
        None
    };
    Ok(placement_from_lines(Some(first), second))
}

/// Parses the `grid-area` shorthand into row and column placements.
///
/// A lone custom identifier names a `grid-template-areas` area. Otherwise the
/// four line slots are `row-start / column-start / row-end / column-end`;
/// missing slots stay `auto`, so `grid-area: 1 / 1` pins the item's top-left
/// corner.
pub(in crate::stylesheet) fn parse_grid_area_declarations(
    input: &mut Parser<'_>,
) -> Result<Vec<Declaration>, ParseError<()>> {
    if let Ok(name) = input.try_parse(|input| {
        let name = input.expect_ident_cloned()?;
        if name.eq_ignore_ascii_case("auto") || name.eq_ignore_ascii_case("span") {
            return Err(ParseError::<()>::unexpected_token());
        }
        Ok(name)
    }) {
        return Ok(vec![Declaration::GridAreaName(name.as_ref().into())]);
    }

    let mut lines = Vec::with_capacity(4);
    loop {
        lines.push(GridLine::parse(input)?);
        if input.try_parse(|input| input.expect_delim('/')).is_err() {
            break;
        }
        if lines.len() == 4 {
            return Err(ParseError::unexpected_token());
        }
    }
    Ok(vec![
        Declaration::GridRow(placement_from_lines(
            lines.first().copied(),
            lines.get(2).copied(),
        )),
        Declaration::GridColumn(placement_from_lines(
            lines.get(1).copied(),
            lines.get(3).copied(),
        )),
    ])
}

/// Parses `grid-template-areas`.
///
/// Each quoted string is one row of whitespace-separated area names; a cell of
/// dots is empty. Every row must have the same number of cells. `none` clears
/// the template.
pub(in crate::stylesheet) fn parse_grid_template_areas(
    input: &mut Parser<'_>,
) -> Result<Vec<Vec<Box<str>>>, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("none"))
        .is_ok()
    {
        return Ok(Vec::new());
    }

    let mut rows: Vec<Vec<Box<str>>> = Vec::new();
    while !input.is_exhausted() {
        let Token::QuotedString(value) = input.next()? else {
            return Err(ParseError::unexpected_token());
        };
        let row = parse_grid_area_row(value.as_ref());
        if row.is_empty() {
            return Err(ParseError::unexpected_token());
        }
        rows.push(row);
    }

    let Some(columns) = rows.first().map(Vec::len) else {
        return Err(ParseError::unexpected_token());
    };
    if rows.iter().any(|row| row.len() != columns) {
        return Err(ParseError::unexpected_token());
    }
    Ok(rows)
}

/// Parses `grid-auto-flow`.
///
/// Row flow is supported, including `dense`; the two keywords may appear in
/// either order. `column` is rejected so the declaration falls back to the
/// initial row flow instead of pretending to create implicit columns.
pub(in crate::stylesheet) fn parse_grid_auto_flow(
    input: &mut Parser<'_>,
) -> Result<GridAutoFlow, ParseError<()>> {
    let mut row = false;
    let mut dense = false;
    while !input.is_exhausted() {
        let name = input.expect_ident()?.to_ascii_lowercase();
        match name.as_str() {
            "row" if !row => row = true,
            "dense" if !dense => dense = true,
            _ => return Err(ParseError::unexpected_token()),
        }
    }
    if !row && !dense {
        return Err(ParseError::unexpected_token());
    }
    Ok(if dense {
        GridAutoFlow::RowDense
    } else {
        GridAutoFlow::Row
    })
}

pub(in crate::stylesheet) fn parse_flex_factor(
    input: &mut Parser<'_>,
) -> Result<f32, ParseError<()>> {
    let value = input.expect_number()?;
    if value.is_finite() && value >= 0.0 {
        Ok(value)
    } else {
        Err(ParseError::unexpected_token())
    }
}

pub(in crate::stylesheet) fn parse_flex_basis(
    input: &mut Parser<'_>,
) -> Result<Dimension, ParseError<()>> {
    let basis = parse_dimension(input)?;
    let valid = match basis {
        Dimension::Px(value) | Dimension::Percent(value) => value >= 0.0,
        Dimension::Calc(value) => value.px >= 0.0 || value.percent > 0.0,
        Dimension::Math { .. }
        | Dimension::Auto
        | Dimension::MinContent
        | Dimension::MaxContent => true,
    };
    if valid {
        Ok(basis)
    } else {
        Err(ParseError::unexpected_token())
    }
}

/// Parses the `flex` shorthand into grow, shrink and basis.
///
/// The shorthand accepts the `none`, `auto` and `initial` keywords, one or two
/// non-negative numbers, and an optional basis. As in CSS, a number with no
/// explicit basis uses `0%`.
pub(in crate::stylesheet) fn parse_flex(
    input: &mut Parser<'_>,
) -> Result<(f32, f32, Dimension), ParseError<()>> {
    if let Ok(ident) =
        input.try_parse(|input| input.expect_ident().map(|ident| ident.to_ascii_lowercase()))
    {
        return match ident.as_str() {
            "none" => Ok((0.0, 0.0, Dimension::Auto)),
            "auto" => Ok((1.0, 1.0, Dimension::Auto)),
            "initial" => Ok((0.0, 1.0, Dimension::Auto)),
            _ => Err(ParseError::unexpected_token()),
        };
    }

    let mut grow = None;
    let mut shrink = None;
    let mut basis = None;
    while !input.is_exhausted() {
        if grow.is_none()
            && let Ok(value) = input.try_parse(parse_flex_factor)
        {
            grow = Some(value);
            continue;
        }
        if shrink.is_none()
            && let Ok(value) = input.try_parse(parse_flex_factor)
        {
            shrink = Some(value);
            continue;
        }
        if basis.is_none() {
            basis = Some(parse_flex_basis(input)?);
            continue;
        }
        return Err(ParseError::unexpected_token());
    }

    if grow.is_none() && basis.is_none() {
        return Err(ParseError::unexpected_token());
    }
    Ok((
        grow.unwrap_or(1.0),
        shrink.unwrap_or(1.0),
        basis.unwrap_or(Dimension::Percent(0.0)),
    ))
}

pub(in crate::stylesheet) fn parse_integer(input: &mut Parser<'_>) -> Result<i32, ParseError<()>> {
    input.expect_integer().map_err(Into::into)
}

pub(in crate::stylesheet) fn parse_line_clamp(
    input: &mut Parser<'_>,
) -> Result<Option<u32>, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("none"))
        .is_ok()
    {
        return Ok(None);
    }
    let value = parse_integer(input)?;
    Ok(Some(value.max(0) as u32))
}

pub(in crate::stylesheet) fn parse_gap(
    input: &mut Parser<'_>,
) -> Result<(f32, f32), ParseError<()>> {
    let row = parse_gap_length(input)?;
    let column = input.try_parse(parse_gap_length).unwrap_or(row);
    input.expect_exhausted()?;
    Ok((row, column))
}

pub(in crate::stylesheet) fn parse_gap_length(
    input: &mut Parser<'_>,
) -> Result<f32, ParseError<()>> {
    if input
        .try_parse(|input| input.expect_ident_matching("normal"))
        .is_ok()
    {
        return Ok(0.0);
    }
    parse_non_negative_length(input)
}

pub(in crate::stylesheet) fn parse_justify_content(
    input: &mut Parser<'_>,
) -> Result<JustifyContent, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "flex-start" | "start" | "left" => Ok(JustifyContent::FlexStart),
        "flex-end" | "end" | "right" => Ok(JustifyContent::FlexEnd),
        "center" => Ok(JustifyContent::Center),
        "space-between" => Ok(JustifyContent::SpaceBetween),
        "space-around" => Ok(JustifyContent::SpaceAround),
        "space-evenly" => Ok(JustifyContent::SpaceEvenly),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_align_items(
    input: &mut Parser<'_>,
) -> Result<AlignItems, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "flex-start" | "start" => Ok(AlignItems::FlexStart),
        "flex-end" | "end" => Ok(AlignItems::FlexEnd),
        "center" => Ok(AlignItems::Center),
        "stretch" => Ok(AlignItems::Stretch),
        _ => Err(ParseError::unexpected_token()),
    }
}

pub(in crate::stylesheet) fn parse_align_self(
    input: &mut Parser<'_>,
) -> Result<AlignSelf, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "auto" => Ok(AlignSelf::Auto),
        "flex-start" | "start" => Ok(AlignSelf::FlexStart),
        "flex-end" | "end" => Ok(AlignSelf::FlexEnd),
        "center" => Ok(AlignSelf::Center),
        "stretch" => Ok(AlignSelf::Stretch),
        _ => Err(ParseError::unexpected_token()),
    }
}

/// Parses `justify-items`, the inline-axis alignment of grid items.
///
/// It reuses the `AlignItems` values; `normal` behaves like `stretch` for grid
/// items, and `left`/`right` map to the start/end edges.
pub(in crate::stylesheet) fn parse_justify_items(
    input: &mut Parser<'_>,
) -> Result<AlignItems, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "normal" | "stretch" => Ok(AlignItems::Stretch),
        "flex-start" | "start" | "left" => Ok(AlignItems::FlexStart),
        "flex-end" | "end" | "right" => Ok(AlignItems::FlexEnd),
        "center" => Ok(AlignItems::Center),
        _ => Err(ParseError::unexpected_token()),
    }
}

/// Parses `justify-self`, the inline-axis alignment of one grid item.
pub(in crate::stylesheet) fn parse_justify_self(
    input: &mut Parser<'_>,
) -> Result<AlignSelf, ParseError<()>> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    match name.as_str() {
        "auto" => Ok(AlignSelf::Auto),
        "normal" | "stretch" => Ok(AlignSelf::Stretch),
        "flex-start" | "start" | "left" => Ok(AlignSelf::FlexStart),
        "flex-end" | "end" | "right" => Ok(AlignSelf::FlexEnd),
        "center" => Ok(AlignSelf::Center),
        _ => Err(ParseError::unexpected_token()),
    }
}
