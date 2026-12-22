// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_engine::{
    BorderStyle, Clear, Color, ComputedStyle, Dimension, Display, Document, FloatSide, FontStyle,
    FontWeight, LineHeight, MarginValue, Margins, NodeData, NodeId, Padding, StyleTree,
    TextDecoration, TextTransform,
};

/// Renders the computed style of every element as indented plain text.
pub(crate) fn dump(document: &Document, styles: &StyleTree) -> String {
    let mut output = String::new();
    write_node(document, styles, document.root(), 0, &mut output);
    output
}

fn write_node(
    document: &Document,
    styles: &StyleTree,
    node: NodeId,
    depth: usize,
    output: &mut String,
) {
    let Some(data) = document.node(node).map(|node| node.data()) else {
        return;
    };

    if let NodeData::Element(element) = data
        && let Some(style) = styles.get(node)
    {
        for _ in 0..depth {
            output.push_str("  ");
        }
        output.push('<');
        output.push_str(element.name());
        output.push_str("> ");
        write_style(style, output);
        output.push('\n');
    }

    for child in document.children(node) {
        write_node(document, styles, child, depth + 1, output);
    }
}

fn write_style(style: &ComputedStyle, output: &mut String) {
    output.push_str("display: ");
    output.push_str(match style.display {
        Display::None => "none",
        Display::Block => "block",
        Display::FlowRoot => "flow-root",
        Display::Inline => "inline",
        Display::Contents => "contents",
        Display::InlineBlock => "inline-block",
        Display::Flex => "flex",
        Display::Grid => "grid",
        Display::InlineFlex => "inline-flex",
        Display::InlineGrid => "inline-grid",
        Display::Table => "table",
        Display::InlineTable => "inline-table",
        Display::TableRow => "table-row",
        Display::TableRowGroup => "table-row-group",
        Display::TableHeaderGroup => "table-header-group",
        Display::TableFooterGroup => "table-footer-group",
        Display::TableCell => "table-cell",
        Display::TableColumn => "table-column",
        Display::TableColumnGroup => "table-column-group",
        Display::ListItem => "list-item",
    });

    output.push_str("; color: ");
    output.push_str(&format_color(style.color));

    output.push_str("; background-color: ");
    output.push_str(&format_color(style.background_color));

    output.push_str(&format!("; font-size: {}px", style.font_size));
    output.push_str(&format!("; letter-spacing: {}px", style.letter_spacing));

    output.push_str("; text-transform: ");
    output.push_str(match style.text_transform {
        TextTransform::None => "none",
        TextTransform::Uppercase => "uppercase",
        TextTransform::Lowercase => "lowercase",
        TextTransform::Capitalize => "capitalize",
    });

    output.push_str("; text-decoration: ");
    output.push_str(&format_text_decoration(style.text_decoration));

    output.push_str("; float: ");
    output.push_str(match style.float {
        FloatSide::None => "none",
        FloatSide::Left => "left",
        FloatSide::Right => "right",
    });
    output.push_str("; clear: ");
    output.push_str(match style.clear {
        Clear::None => "none",
        Clear::Left => "left",
        Clear::Right => "right",
        Clear::Both => "both",
    });

    output.push_str("; line-height: ");
    match style.line_height {
        LineHeight::Normal => output.push_str("normal"),
        LineHeight::Number(value) => output.push_str(&format!("{value}")),
        LineHeight::Px(value) => output.push_str(&format!("{value}px")),
    }

    output.push_str("; font-weight: ");
    output.push_str(match style.font_weight {
        FontWeight::Normal => "normal",
        FontWeight::Bold => "bold",
    });

    output.push_str("; font-style: ");
    output.push_str(match style.font_style {
        FontStyle::Normal => "normal",
        FontStyle::Italic => "italic",
    });

    output.push_str("; margin: ");
    output.push_str(&format_margins(style.margin));

    output.push_str("; padding: ");
    output.push_str(&format_padding(style.padding));

    if style.outline_style == BorderStyle::Solid {
        output.push_str(&format!(
            "; outline: {}px solid {} offset {}px",
            style.outline_width,
            format_color(style.outline_color),
            style.outline_offset
        ));
    }
}

fn format_text_decoration(decoration: TextDecoration) -> String {
    let mut parts = Vec::new();
    if decoration.underline {
        parts.push("underline");
    }
    if decoration.overline {
        parts.push("overline");
    }
    if decoration.line_through {
        parts.push("line-through");
    }
    if parts.is_empty() {
        "none".to_owned()
    } else {
        parts.join(" ")
    }
}

fn format_margins(margins: Margins) -> String {
    let side = |value: MarginValue| match value {
        MarginValue::Auto => "auto".to_string(),
        MarginValue::Px(value) => format!("{value}px"),
        MarginValue::Percent(value) => format!("{value}%"),
    };
    let top = side(margins.top);
    let right = side(margins.right);
    let bottom = side(margins.bottom);
    let left = side(margins.left);
    if top == right && top == bottom && top == left {
        top
    } else {
        format!("{top} {right} {bottom} {left}")
    }
}

fn format_padding(padding: Padding) -> String {
    if padding.top == padding.right && padding.top == padding.bottom && padding.top == padding.left
    {
        format_dimension(padding.top)
    } else {
        format!(
            "{} {} {} {}",
            format_dimension(padding.top),
            format_dimension(padding.right),
            format_dimension(padding.bottom),
            format_dimension(padding.left)
        )
    }
}

fn format_dimension(dimension: Dimension) -> String {
    match dimension {
        Dimension::Px(value) => format!("{value}px"),
        Dimension::Percent(value) => format!("{value}%"),
        Dimension::Auto => "auto".to_owned(),
        other => format!("{other:?}"),
    }
}

fn format_color(color: Color) -> String {
    if color.alpha == 255 {
        format!("#{:02x}{:02x}{:02x}", color.red, color.green, color.blue)
    } else {
        format!(
            "rgba({}, {}, {}, {:.2})",
            color.red,
            color.green,
            color.blue,
            f32::from(color.alpha) / 255.0
        )
    }
}
