// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_css::{
    AlignItems, AlignSelf, BorderColors, BorderStyle, BoxSizing, CalcLength, Clear, Color,
    ComputedStyle, Dimension, Display, Edges, FlexDirection, FlexWrap, FloatSide, FontFamily,
    FontStyle, FontWeight, GenericFontFamily, GradientDirection, GridAutoFlow, JustifyContent,
    LineHeight, MarginValue, Margins, MaxHeight, MinHeight, Overflow, OverflowWrap, Padding,
    Position, PseudoElement, ScrollSnapAlign, ScrollSnapType, StyleProgram, StyleSheet, StyleTree,
    TextAlign, TextDecoration, TextTransform, TrackBreadth, TrackSize, VerticalAlign, WhiteSpace,
    stylesheets_from_document,
};
use nav_dom::{Attribute, Document, NodeId};

fn element(
    document: &mut Document,
    parent: NodeId,
    name: &str,
    attributes: &[(&str, &str)],
) -> NodeId {
    let node = document.create_element(
        name,
        attributes
            .iter()
            .map(|(name, value)| Attribute::new(*name, *value)),
    );
    document.append_child(parent, node).expect("append element");
    node
}

fn foreign_element(document: &mut Document, parent: NodeId, namespace: &str, name: &str) -> NodeId {
    let node =
        document.create_element_in_namespace(namespace, name, std::iter::empty::<Attribute>());
    document.append_child(parent, node).expect("append element");
    node
}

fn text(document: &mut Document, parent: NodeId, contents: &str) -> NodeId {
    let node = document.create_text(contents);
    document.append_child(parent, node).expect("append text");
    node
}

fn style(tree: &StyleTree, node: NodeId) -> &ComputedStyle {
    tree.get(node).expect("computed style")
}

#[test]
fn applies_user_agent_defaults() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let head = element(&mut document, html, "head", &[]);
    let body = element(&mut document, html, "body", &[]);
    let div = element(&mut document, body, "div", &[]);
    let span = element(&mut document, body, "span", &[]);

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, head).display, Display::None);
    assert_eq!(style(&tree, div).display, Display::Block);
    assert_eq!(style(&tree, span).display, Display::Inline);
    assert_eq!(style(&tree, body).margin.top.px(), 8.0);
    assert_eq!(style(&tree, body).font_size, 16.0);
}

#[test]
fn cascades_by_specificity() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(
        &mut document,
        body,
        "p",
        &[("class", "note"), ("id", "main")],
    );
    let sheets = [StyleSheet::parse(
        "p { color: red; } .note { color: green; } #main { color: blue; } p { color: black; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::BLUE);
}

#[test]
fn source_order_breaks_specificity_ties() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse("p { color: red; } p { color: blue; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::BLUE);
}

#[test]
fn inline_style_wins_over_stylesheet() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[("style", "color: green")]);
    let sheets = [StyleSheet::parse("p { color: red; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::GREEN);
}

#[test]
fn important_declarations_beat_normal_ones() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[("style", "color: green")]);
    let sheets = [StyleSheet::parse("p { color: red !important; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::RED);
}

#[test]
fn matches_descendant_and_compound_selectors() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let section = element(&mut document, body, "section", &[]);
    let paragraph = element(&mut document, section, "p", &[("class", "note")]);
    let other = element(&mut document, section, "p", &[("class", "other")]);
    let sheets = [StyleSheet::parse(
        "div p { color: purple; } section p.note { display: none; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).display, Display::None);
    assert_eq!(style(&tree, other).display, Display::Block);
    assert_eq!(style(&tree, other).color, Color::BLACK);
}

#[test]
fn matches_attribute_presence_and_value_selectors() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let first = element(&mut document, body, "p", &[("data-role", "primary")]);
    let second = element(&mut document, body, "p", &[("data-role", "secondary")]);
    let plain = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "p[data-role] { color: green; } p[data-role=\"primary\"] { color: blue; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, first).color, Color::BLUE);
    assert_eq!(style(&tree, second).color, Color::GREEN);
    assert_eq!(style(&tree, plain).color, Color::BLACK);
}

#[test]
fn hides_elements_with_the_hidden_attribute() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let hidden = element(&mut document, body, "div", &[("hidden", "")]);
    let visible = element(&mut document, body, "div", &[]);

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, hidden).display, Display::None);
    assert_eq!(style(&tree, visible).display, Display::Block);

    let sheets = [StyleSheet::parse("[hidden] { display: block; }")];
    let overridden = StyleTree::compute(&document, &sheets);
    assert_eq!(style(&overridden, hidden).display, Display::Block);
}

#[test]
fn parses_margin_and_padding_shorthands() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "p { margin: 1px 2px 3px; padding: 4px; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);
    let computed = style(&tree, paragraph);

    assert_eq!(computed.margin.top.px(), 1.0);
    assert_eq!(computed.margin.right.px(), 2.0);
    assert_eq!(computed.margin.bottom.px(), 3.0);
    assert_eq!(computed.margin.left.px(), 2.0);
    assert_eq!(computed.padding.top.resolve(0.0), Some(4.0));
    assert_eq!(computed.padding.left.resolve(0.0), Some(4.0));
}

#[test]
fn parses_automatic_margins() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let shorthand = element(
        &mut document,
        body,
        "div",
        &[("style", "margin: auto 10px")],
    );
    let single = element(
        &mut document,
        body,
        "section",
        &[("style", "margin-left: auto; margin-top: 4px")],
    );
    let child = element(&mut document, single, "span", &[]);

    let tree = StyleTree::compute(&document, &[]);

    let shorthand_style = style(&tree, shorthand);
    assert!(shorthand_style.margin.top.is_auto());
    assert_eq!(shorthand_style.margin.right, MarginValue::Px(10.0));
    assert!(shorthand_style.margin.bottom.is_auto());
    assert_eq!(shorthand_style.margin.left, MarginValue::Px(10.0));

    let single_style = style(&tree, single);
    assert_eq!(single_style.margin.top, MarginValue::Px(4.0));
    assert!(single_style.margin.left.is_auto());
    assert!(!single_style.margin.right.is_auto());

    // Margins are not inherited.
    let child_style = style(&tree, child);
    assert_eq!(child_style.margin, Margins::ZERO);
}

#[test]
fn parses_inline_block_display() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let inline_block = element(
        &mut document,
        body,
        "div",
        &[("style", "display:inline-block")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, inline_block).display, Display::InlineBlock);
}

#[test]
fn parses_hex_and_named_colors() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "p { color: #00ff00; background-color: white; font-weight: bold; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);
    let computed = style(&tree, paragraph);

    assert_eq!(computed.color, Color::rgb(0, 255, 0));
    assert_eq!(computed.background_color, Color::WHITE);
    assert_eq!(computed.font_weight, FontWeight::Bold);
}

#[test]
fn parses_percentage_dimensions() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let div = element(&mut document, body, "div", &[]);
    let sheets = [StyleSheet::parse("div { width: 50%; height: 25%; }")];

    let tree = StyleTree::compute(&document, &sheets);
    let computed = style(&tree, div);

    assert_eq!(computed.width, Dimension::Percent(50.0));
    assert_eq!(computed.height, Dimension::Percent(25.0));
}

#[test]
fn parses_min_and_max_width() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let sized = element(
        &mut document,
        body,
        "div",
        &[("style", "min-width: 20px; max-width: 75%")],
    );
    let uncapped = element(
        &mut document,
        body,
        "section",
        &[("style", "max-width: none")],
    );
    let automatic = element(&mut document, body, "p", &[("style", "min-width: auto")]);
    let invalid = element(
        &mut document,
        body,
        "span",
        &[("style", "min-width: -10px; max-width: auto")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, sized).min_width, Dimension::Px(20.0));
    assert_eq!(style(&tree, sized).max_width, Dimension::Percent(75.0));
    assert_eq!(style(&tree, uncapped).max_width, Dimension::Auto);
    assert_eq!(style(&tree, automatic).min_width, Dimension::Auto);
    assert_eq!(style(&tree, invalid).min_width, Dimension::Auto);
    assert_eq!(style(&tree, invalid).max_width, Dimension::Auto);
}

#[test]
fn parses_display_contents() {
    let mut document = Document::new();
    let root = document.root();
    let div = element(&mut document, root, "div", &[("style", "display:contents")]);
    let tree = StyleTree::compute(&document, &[]);
    assert_eq!(style(&tree, div).display, Display::Contents);
}

#[test]
fn resolves_variable_backed_arbitrary_max_width() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let shell = element(
        &mut document,
        body,
        "div",
        &[("style", "--thread-width:calc(40rem + 32px)")],
    );
    let content = element(
        &mut document,
        shell,
        "div",
        &[("style", "max-width:var(--thread-width)")],
    );

    let tree = StyleTree::compute(&document, &[]);
    assert_eq!(style(&tree, content).max_width.resolve(800.0), Some(672.0));
}

#[test]
fn min_and_max_width_are_not_inherited() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let parent = element(
        &mut document,
        body,
        "div",
        &[("style", "min-width: 30px; max-width: 40px")],
    );
    let child = element(&mut document, parent, "p", &[]);

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, child).min_width, Dimension::Auto);
    assert_eq!(style(&tree, child).max_width, Dimension::Auto);
}

#[test]
fn parses_solid_borders() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let first = element(&mut document, body, "div", &[]);
    let second = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "div { border: 2px solid #ff0000; } \
         p { border-width: 1px 2px; border-style: solid; border-color: rgb(0, 0, 255); }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    let first_style = style(&tree, first);
    assert_eq!(first_style.border_style.top, BorderStyle::Solid);
    assert_eq!(first_style.border_width, Edges::all(2.0));
    assert_eq!(first_style.border_color.top, Color::RED);
    assert_eq!(first_style.border_edges(), Edges::all(2.0));

    let second_style = style(&tree, second);
    assert_eq!(
        second_style.border_width,
        Edges {
            top: 1.0,
            right: 2.0,
            bottom: 1.0,
            left: 2.0,
        }
    );
    assert_eq!(second_style.border_color.top, Color::BLUE);
}

#[test]
fn parses_per_side_borders_and_longhands() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let div = element(&mut document, body, "div", &[]);
    let sheets = [StyleSheet::parse(
        "div { border: 2px solid red; border-top: 4px solid blue; \
         border-left-width: 6px; border-bottom-style: none; \
         border-right-color: green; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);
    let div_style = style(&tree, div);

    assert_eq!(
        div_style.border_edges(),
        Edges {
            top: 4.0,
            right: 2.0,
            bottom: 0.0,
            left: 6.0,
        }
    );
    assert_eq!(
        div_style.border_color,
        BorderColors {
            top: Color::BLUE,
            right: Color::GREEN,
            bottom: Color::RED,
            left: Color::RED,
        }
    );
    assert_eq!(div_style.border_style.bottom, BorderStyle::None);
}

#[test]
fn border_style_and_color_accept_four_sides() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let div = element(&mut document, body, "div", &[]);
    let sheets = [StyleSheet::parse(
        "div { border-width: 1px; border-style: solid none; \
         border-color: red green blue; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);
    let div_style = style(&tree, div);

    assert_eq!(
        div_style.border_edges(),
        Edges {
            top: 1.0,
            right: 0.0,
            bottom: 1.0,
            left: 0.0,
        }
    );
    assert_eq!(
        div_style.border_color,
        BorderColors {
            top: Color::RED,
            right: Color::GREEN,
            bottom: Color::BLUE,
            left: Color::GREEN,
        }
    );
}

#[test]
fn border_style_none_hides_the_border() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let div = element(&mut document, body, "div", &[]);
    let sheets = [StyleSheet::parse(
        "div { border: 3px solid red; border-style: none; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, div).border_edges(), Edges::ZERO);
}

#[test]
fn parses_overflow() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let hidden = element(&mut document, body, "div", &[("class", "hidden")]);
    let visible = element(&mut document, body, "div", &[]);
    let sheets = [StyleSheet::parse("div.hidden { overflow: hidden; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, hidden).overflow, Overflow::Hidden);
    assert_eq!(style(&tree, visible).overflow, Overflow::Visible);
}

#[test]
fn parses_overflow_axes_independently() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let container = element(&mut document, body, "div", &[]);
    let sheets = [StyleSheet::parse(
        "div { overflow-x: auto; overflow-y: hidden; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, container).overflow_x, Overflow::Auto);
    assert_eq!(style(&tree, container).overflow_y, Overflow::Hidden);
    assert_eq!(style(&tree, body).overflow_x, Overflow::Visible);
}

#[test]
fn distinguishes_scrollable_and_clipping_overflow() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let auto = element(&mut document, body, "div", &[("class", "auto")]);
    let scroll = element(&mut document, body, "div", &[("class", "scroll")]);
    let hidden = element(&mut document, body, "div", &[("class", "hidden")]);
    let sheets = [StyleSheet::parse(
        ".auto { overflow: auto; } .scroll { overflow: scroll; } .hidden { overflow: hidden; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, auto).overflow, Overflow::Auto);
    assert_eq!(style(&tree, scroll).overflow, Overflow::Scroll);
    assert_eq!(style(&tree, hidden).overflow, Overflow::Hidden);
}

#[test]
fn parses_scroll_snap_type_and_alignment() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let container = element(&mut document, body, "div", &[]);
    let child = element(&mut document, container, "section", &[]);
    let sheets = [StyleSheet::parse(
        "div { scroll-snap-type: x mandatory; } section { scroll-snap-align: center; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(
        style(&tree, container).scroll_snap_type,
        ScrollSnapType::XMandatory
    );
    assert_eq!(
        style(&tree, child).scroll_snap_align,
        ScrollSnapAlign::Center
    );
}

#[test]
fn parses_float_and_clear_values() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let float = element(&mut document, body, "div", &[]);
    let cleared = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "div { float: right; } p { clear: both; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, float).float, FloatSide::Right);
    assert_eq!(style(&tree, cleared).clear, Clear::Both);
}

#[test]
fn parses_solid_background_shorthand() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let sheets = [StyleSheet::parse("body { background: #0f0f0f; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, body).background_color, Color::rgb(15, 15, 15));
}

#[test]
fn parses_linear_gradient_backgrounds() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let right = element(&mut document, body, "div", &[("id", "right")]);
    let corner = element(&mut document, body, "div", &[("id", "corner")]);
    let stops = element(&mut document, body, "div", &[("id", "stops")]);
    let angle = element(&mut document, body, "div", &[("id", "angle")]);
    let shorthand = element(&mut document, body, "div", &[("id", "shorthand")]);
    let cleared = element(&mut document, body, "div", &[("id", "cleared")]);
    let invalid = element(&mut document, body, "div", &[("id", "invalid")]);
    let sheets = [StyleSheet::parse(
        "body { margin: 0; } \
         #right { background-image: linear-gradient(to right, red, blue); } \
         #corner { background-image: linear-gradient(to bottom left, red 10%, blue 90%); } \
         #stops { background-image: linear-gradient(45deg, red, green 25%, blue); } \
         #angle { background-image: linear-gradient(0.25turn, red, blue); } \
         #shorthand { background: linear-gradient(to bottom, red, blue); } \
         #cleared { background-image: none; } \
         #invalid { background-image: linear-gradient(red); }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    let gradient = match &style(&tree, right).background_image {
        Some(nav_css::BackgroundImage::Gradient(gradient)) => gradient.as_ref(),
        other => panic!("right gradient: {other:?}"),
    };
    assert_eq!(gradient.direction, GradientDirection::Angle(90.0));
    assert_eq!(gradient.stops.len(), 2);
    assert_eq!(gradient.stops[0].color, Color::RED);
    assert_eq!(gradient.stops[0].position, 0.0);
    assert_eq!(gradient.stops[1].color, Color::BLUE);
    assert_eq!(gradient.stops[1].position, 1.0);

    let gradient = match &style(&tree, corner).background_image {
        Some(nav_css::BackgroundImage::Gradient(gradient)) => gradient.as_ref(),
        other => panic!("corner gradient: {other:?}"),
    };
    assert_eq!(
        gradient.direction,
        GradientDirection::Corner {
            right: false,
            bottom: true
        }
    );
    assert_eq!(gradient.stops[0].position, 0.1);
    assert_eq!(gradient.stops[1].position, 0.9);

    let gradient = match &style(&tree, stops).background_image {
        Some(nav_css::BackgroundImage::Gradient(gradient)) => gradient.as_ref(),
        other => panic!("stops gradient: {other:?}"),
    };
    assert_eq!(gradient.direction, GradientDirection::Angle(45.0));
    assert_eq!(gradient.stops.len(), 3);
    assert_eq!(gradient.stops[1].color, Color::GREEN);
    assert_eq!(gradient.stops[1].position, 0.25);

    let gradient = match &style(&tree, angle).background_image {
        Some(nav_css::BackgroundImage::Gradient(gradient)) => gradient.as_ref(),
        other => panic!("angle gradient: {other:?}"),
    };
    assert_eq!(gradient.direction, GradientDirection::Angle(90.0));

    assert!(style(&tree, shorthand).background_image.is_some());
    assert!(style(&tree, cleared).background_image.is_none());
    // A gradient with a single stop is invalid.
    assert!(style(&tree, invalid).background_image.is_none());
}

#[test]
fn parses_background_images_and_layers() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let quoted = element(&mut document, body, "div", &[("id", "quoted")]);
    let shorthand = element(&mut document, body, "div", &[("id", "shorthand")]);
    let longhands = element(&mut document, body, "div", &[("id", "longhands")]);
    let single = element(&mut document, body, "div", &[("id", "single")]);

    let sheets = [StyleSheet::parse(
        "#quoted { background-image: url(\"hero.png\"); } \
         #shorthand { background: url(hero.png) center/cover no-repeat #123456; } \
         #longhands { background-size: 10px auto; background-position: right bottom; \
                      background-repeat: repeat-x; } \
         #single { background-position: top; }",
    )];
    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(
        style(&tree, quoted).background_image,
        Some(nav_css::BackgroundImage::Url("hero.png".to_owned()))
    );

    let shorthand = style(&tree, shorthand);
    assert_eq!(
        shorthand.background_image,
        Some(nav_css::BackgroundImage::Url("hero.png".to_owned()))
    );
    assert_eq!(shorthand.background_size, nav_css::BackgroundSize::Cover);
    assert_eq!(
        shorthand.background_position,
        nav_css::BackgroundPosition {
            x: Dimension::Percent(50.0),
            y: Dimension::Percent(50.0),
        }
    );
    assert_eq!(
        shorthand.background_repeat,
        nav_css::BackgroundRepeat::NoRepeat
    );
    assert_eq!(shorthand.background_color, Color::rgb(0x12, 0x34, 0x56));

    let longhands = style(&tree, longhands);
    assert_eq!(
        longhands.background_size,
        nav_css::BackgroundSize::Explicit(Dimension::Px(10.0), Dimension::Auto)
    );
    assert_eq!(
        longhands.background_position,
        nav_css::BackgroundPosition {
            x: Dimension::Percent(100.0),
            y: Dimension::Percent(100.0),
        }
    );
    assert_eq!(
        longhands.background_repeat,
        nav_css::BackgroundRepeat::RepeatX
    );

    // A single vertical keyword centers the other axis.
    assert_eq!(
        style(&tree, single).background_position,
        nav_css::BackgroundPosition {
            x: Dimension::Percent(50.0),
            y: Dimension::Percent(0.0),
        }
    );
}

#[test]
fn parses_border_radius_values() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let rounded = element(&mut document, body, "div", &[]);
    let sheets = [StyleSheet::parse("div { border-radius: 0 8px 8px 0; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, rounded).border_radius.top_left, 0.0);
    assert_eq!(style(&tree, rounded).border_radius.top_right, 8.0);
    assert_eq!(style(&tree, rounded).border_radius.bottom_right, 8.0);
    assert_eq!(style(&tree, rounded).border_radius.bottom_left, 0.0);
}

#[test]
fn parses_max_height_viewport_units() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let image = element(&mut document, body, "img", &[]);
    let sheets = [StyleSheet::parse("img { max-height: 75vh; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, image).max_height, MaxHeight::Vh(75.0));
}

#[test]
fn parses_min_height() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let pixels = element(&mut document, body, "div", &[("id", "pixels")]);
    let viewport = element(&mut document, body, "div", &[("id", "viewport")]);
    let auto = element(&mut document, body, "div", &[("id", "auto")]);
    let invalid = element(&mut document, body, "div", &[("id", "invalid")]);
    let sheets = [StyleSheet::parse(
        "#pixels { min-height: 40px; } \
         #viewport { min-height: 50vh; } \
         #auto { min-height: 10px; min-height: auto; } \
         #invalid { min-height: -1px; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, pixels).min_height, MinHeight::Px(40.0));
    assert_eq!(style(&tree, viewport).min_height, MinHeight::Vh(50.0));
    assert_eq!(style(&tree, auto).min_height, MinHeight::Auto);
    assert_eq!(style(&tree, invalid).min_height, MinHeight::Auto);
}

#[test]
fn parses_and_inherits_white_space() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let nowrap = element(&mut document, body, "div", &[]);
    let span = element(&mut document, nowrap, "span", &[]);
    let normal = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "div { white-space: nowrap; } p { white-space: normal; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, nowrap).white_space, WhiteSpace::Nowrap);
    assert_eq!(style(&tree, span).white_space, WhiteSpace::Nowrap);
    assert_eq!(style(&tree, normal).white_space, WhiteSpace::Normal);
}

#[test]
fn parses_box_sizing() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let border_box = element(&mut document, body, "div", &[]);
    let content_box = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "div { box-sizing: border-box; } p { box-sizing: content-box; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, border_box).box_sizing, BoxSizing::BorderBox);
    assert_eq!(style(&tree, content_box).box_sizing, BoxSizing::ContentBox);
    assert_eq!(style(&tree, body).box_sizing, BoxSizing::ContentBox);
}

#[test]
fn parses_and_inherits_text_align() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let centered = element(&mut document, body, "div", &[]);
    let span = element(&mut document, centered, "span", &[]);
    let right = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "body { text-align: center; } p { text-align: right; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, centered).text_align, TextAlign::Center);
    assert_eq!(style(&tree, span).text_align, TextAlign::Center);
    assert_eq!(style(&tree, right).text_align, TextAlign::Right);
}

#[test]
fn parses_rgb_and_rgba_color_functions() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let span = element(&mut document, body, "span", &[]);
    let sheets = [StyleSheet::parse(
        "p { color: rgb(10, 20, 30); background-color: rgba(200, 100, 50, 0.25); } \
         span { color: rgb(100% 0% 50%); }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    let paragraph_style = style(&tree, paragraph);
    assert_eq!(paragraph_style.color, Color::rgb(10, 20, 30));
    assert_eq!(
        paragraph_style.background_color,
        Color::rgba(200, 100, 50, 0.25)
    );
    assert_eq!(style(&tree, span).color, Color::rgb(255, 0, 128));
}

#[test]
fn ignores_invalid_color_functions() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse("p { color: rgb(1, 2); }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::BLACK);
}

#[test]
fn ignores_invalid_declarations_and_unknown_properties() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "p { color: notacolor; border: 1px solid red; display: block; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);
    let computed = style(&tree, paragraph);

    assert_eq!(computed.color, Color::BLACK);
    assert_eq!(computed.display, Display::Block);
}

#[test]
fn matches_child_combinator() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let div = element(&mut document, body, "div", &[]);
    let child = element(&mut document, div, "p", &[]);
    let section = element(&mut document, div, "section", &[]);
    let grandchild = element(&mut document, section, "p", &[]);
    let sheets = [StyleSheet::parse("div > p { color: red; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, child).color, Color::RED);
    assert_eq!(style(&tree, grandchild).color, Color::BLACK);
}

#[test]
fn matches_child_combinator_without_whitespace() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let div = element(&mut document, body, "div", &[]);
    let paragraph = element(&mut document, div, "p", &[]);
    let sheets = [StyleSheet::parse("div>p { color: red; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::RED);
}

#[test]
fn matches_chained_child_combinators() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let div = element(&mut document, body, "div", &[]);
    let section = element(&mut document, div, "section", &[]);
    let paragraph = element(&mut document, section, "p", &[]);
    let wrapper = element(&mut document, section, "div", &[]);
    let nested = element(&mut document, wrapper, "p", &[]);
    let sheets = [StyleSheet::parse("div > section > p { color: red; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::RED);
    assert_eq!(style(&tree, nested).color, Color::BLACK);
}

#[test]
fn matches_adjacent_sibling_combinator() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let _heading = element(&mut document, body, "h1", &[]);
    let first = element(&mut document, body, "p", &[]);
    let second = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse("h1 + p { color: red; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, first).color, Color::RED);
    assert_eq!(style(&tree, second).color, Color::BLACK);
}

#[test]
fn matches_subsequent_sibling_combinator() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let _heading = element(&mut document, body, "h1", &[]);
    let first = element(&mut document, body, "p", &[]);
    let second = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse("h1 ~ p { color: red; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, first).color, Color::RED);
    assert_eq!(style(&tree, second).color, Color::RED);
}

#[test]
fn sibling_combinators_ignore_non_element_nodes() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let _heading = element(&mut document, body, "h1", &[]);
    text(&mut document, body, "between");
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse("h1 + p { color: red; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::RED);
}

#[test]
fn applies_matching_media_queries() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "@media (min-width: 600px) { p { color: red; } }",
    )];

    let narrow = StyleTree::compute_with_viewport(&document, &sheets, 500.0);
    let wide = StyleTree::compute_with_viewport(&document, &sheets, 800.0);

    assert_eq!(style(&narrow, paragraph).color, Color::BLACK);
    assert_eq!(style(&wide, paragraph).color, Color::RED);
}

#[test]
fn evaluates_prefers_color_scheme_media_queries() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "@media (prefers-color-scheme: dark) { p { color: white; } } \
         @media (prefers-color-scheme: light) { \
           p { color: black; background-color: rgb(17, 17, 17); } \
         }",
    )];

    let light = StyleTree::compute_with_media(&document, &sheets, 800.0, false);
    let dark = StyleTree::compute_with_media(&document, &sheets, 800.0, true);

    assert_eq!(style(&light, paragraph).color, Color::BLACK);
    assert_eq!(
        style(&light, paragraph).background_color,
        Color::rgb(17, 17, 17)
    );
    assert_eq!(style(&dark, paragraph).color, Color::WHITE);
    assert_eq!(style(&dark, paragraph).background_color, Color::TRANSPARENT);
}

#[test]
fn combines_color_scheme_with_width_and_media_type() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "@media screen and (prefers-color-scheme: dark) and (min-width: 600px) { \
           p { color: red; } \
         } \
         @media print and (prefers-color-scheme: dark) { p { color: blue; } } \
         @media (prefers-color-scheme: sepia) { p { color: green; } }",
    )];

    let narrow_dark = StyleTree::compute_with_media(&document, &sheets, 500.0, true);
    let wide_dark = StyleTree::compute_with_media(&document, &sheets, 800.0, true);
    let wide_light = StyleTree::compute_with_media(&document, &sheets, 800.0, false);

    assert_eq!(style(&narrow_dark, paragraph).color, Color::BLACK);
    assert_eq!(style(&wide_dark, paragraph).color, Color::RED);
    assert_eq!(style(&wide_light, paragraph).color, Color::BLACK);
}

#[test]
fn applies_hover_focus_and_active_from_interaction_state() {
    use nav_css::InteractionState;

    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let link = element(&mut document, body, "a", &[("href", "x")]);
    text(&mut document, link, "hello");
    let sheets = [StyleSheet::parse(
        "a { color: black; }          a:hover { color: red; }          a:focus { color: green; }          a:active { color: blue; }          body:hover a { text-decoration: underline; }",
    )];

    let base = StyleTree::compute_with_media(&document, &sheets, 800.0, false);
    assert_eq!(style(&base, link).color, Color::BLACK);

    let hovered = StyleTree::compute_with_interaction(
        &document,
        &sheets,
        800.0,
        false,
        InteractionState {
            hovered: Some(link),
            focused: None,
            active: None,
        },
    );
    assert_eq!(style(&hovered, link).color, Color::RED);
    assert!(style(&hovered, link).text_decoration.underline);

    let focused = StyleTree::compute_with_interaction(
        &document,
        &sheets,
        800.0,
        false,
        InteractionState {
            hovered: None,
            focused: Some(link),
            active: None,
        },
    );
    assert_eq!(style(&focused, link).color, Color::GREEN);

    let active = StyleTree::compute_with_interaction(
        &document,
        &sheets,
        800.0,
        false,
        InteractionState {
            hovered: None,
            focused: None,
            active: Some(link),
        },
    );
    assert_eq!(style(&active, link).color, Color::BLUE);
}

#[test]
fn default_viewport_applies_matching_media_queries() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "@media (min-width: 600px) { p { color: red; } }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::RED);
}

#[test]
fn applies_screen_media_and_ignores_print_media() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "p { color: blue; } @media print { p { color: red; } } @media screen { p { color: green; } }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::GREEN);
}

#[test]
fn combines_media_type_and_width_features() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "@media screen and (max-width: 700px) { p { color: red; } }",
    )];

    let narrow = StyleTree::compute_with_viewport(&document, &sheets, 600.0);
    let wide = StyleTree::compute_with_viewport(&document, &sheets, 800.0);

    assert_eq!(style(&narrow, paragraph).color, Color::RED);
    assert_eq!(style(&wide, paragraph).color, Color::BLACK);
}

#[test]
fn supports_media_query_lists() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "@media (max-width: 500px), (min-width: 900px) { p { color: red; } }",
    )];

    let narrow = StyleTree::compute_with_viewport(&document, &sheets, 400.0);
    let middle = StyleTree::compute_with_viewport(&document, &sheets, 700.0);
    let wide = StyleTree::compute_with_viewport(&document, &sheets, 1000.0);

    assert_eq!(style(&narrow, paragraph).color, Color::RED);
    assert_eq!(style(&middle, paragraph).color, Color::BLACK);
    assert_eq!(style(&wide, paragraph).color, Color::RED);
}

#[test]
fn nested_media_queries_require_all_conditions() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "@media screen { @media (min-width: 600px) { p { color: red; } } }",
    )];

    let narrow = StyleTree::compute_with_viewport(&document, &sheets, 500.0);
    let wide = StyleTree::compute_with_viewport(&document, &sheets, 800.0);

    assert_eq!(style(&narrow, paragraph).color, Color::BLACK);
    assert_eq!(style(&wide, paragraph).color, Color::RED);
}

#[test]
fn unsupported_media_queries_are_ignored() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "p { color: blue; } @media (hover: hover) { p { color: red; } }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::BLUE);
}

#[test]
fn inherits_inherited_properties_from_parent() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse("body { color: blue; font-size: 20px; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::BLUE);
    assert_eq!(style(&tree, paragraph).font_size, 20.0);
}

#[test]
fn resolves_relative_font_sizes() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "font-size: 20px")]);
    let body = element(
        &mut document,
        html,
        "body",
        &[("style", "font-size: 1.5em")],
    );
    let rem = element(&mut document, body, "p", &[("style", "font-size: 2rem")]);
    let percent = element(&mut document, body, "span", &[("style", "font-size: 50%")]);

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, html).font_size, 20.0);
    assert_eq!(style(&tree, body).font_size, 30.0);
    assert_eq!(style(&tree, rem).font_size, 40.0);
    assert_eq!(style(&tree, percent).font_size, 15.0);
}

#[test]
fn root_rem_uses_the_initial_font_size() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "font-size: 2rem")]);
    let body = element(&mut document, html, "body", &[("style", "font-size: 1rem")]);

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, html).font_size, 32.0);
    assert_eq!(style(&tree, body).font_size, 32.0);
}

#[test]
fn resolves_line_height_units() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "font-size: 20px")]);
    let body = element(&mut document, html, "body", &[]);
    let number = element(
        &mut document,
        body,
        "p",
        &[("style", "font-size: 10px; line-height: 1.5")],
    );
    let em = element(
        &mut document,
        body,
        "p",
        &[("style", "font-size: 10px; line-height: 2em")],
    );
    let percent = element(
        &mut document,
        body,
        "p",
        &[("style", "font-size: 10px; line-height: 150%")],
    );
    let px = element(
        &mut document,
        body,
        "p",
        &[("style", "font-size: 40px; line-height: 15px")],
    );
    let normal = element(&mut document, body, "p", &[("style", "font-size: 10px")]);

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, number).line_height, LineHeight::Number(1.5));
    assert_eq!(style(&tree, em).line_height, LineHeight::Px(20.0));
    assert_eq!(style(&tree, percent).line_height, LineHeight::Px(15.0));
    assert_eq!(style(&tree, px).line_height, LineHeight::Px(15.0));
    assert_eq!(style(&tree, normal).line_height, LineHeight::Normal);
}

#[test]
fn line_height_uses_the_final_font_size() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(
        &mut document,
        body,
        "p",
        &[("style", "line-height: 2em; font-size: 20px")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, paragraph).line_height, LineHeight::Px(40.0));
}

#[test]
fn root_line_height_rem_uses_the_root_font_size() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(
        &mut document,
        root,
        "html",
        &[("style", "font-size: 2rem; line-height: 2rem")],
    );
    let body = element(
        &mut document,
        html,
        "body",
        &[("style", "line-height: 1rem")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, html).font_size, 32.0);
    assert_eq!(style(&tree, html).line_height, LineHeight::Px(64.0));
    assert_eq!(style(&tree, body).line_height, LineHeight::Px(32.0));
}

#[test]
fn line_height_inherits_numbers_and_lengths_differently() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let factor = element(
        &mut document,
        body,
        "div",
        &[("style", "font-size: 10px; line-height: 2")],
    );
    let factor_child = element(&mut document, factor, "p", &[("style", "font-size: 30px")]);
    let length = element(
        &mut document,
        body,
        "div",
        &[("style", "font-size: 10px; line-height: 25px")],
    );
    let length_child = element(&mut document, length, "p", &[("style", "font-size: 30px")]);

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(
        style(&tree, factor_child).line_height,
        LineHeight::Number(2.0)
    );
    assert_eq!(style(&tree, factor_child).line_height.used(30.0), 60.0);
    assert_eq!(style(&tree, length_child).line_height, LineHeight::Px(25.0));
    assert_eq!(style(&tree, length_child).line_height.used(30.0), 25.0);
}

#[test]
fn extracts_style_elements_from_the_document() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let head = element(&mut document, html, "head", &[]);
    let style_element = element(&mut document, head, "style", &[]);
    text(&mut document, style_element, "p { color: red; }");
    let body = element(&mut document, html, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);

    let sheets = stylesheets_from_document(&document);
    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(sheets.len(), 1);
    assert_eq!(style(&tree, paragraph).color, Color::RED);
}

#[test]
fn does_not_style_foreign_elements() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let rect = foreign_element(&mut document, body, "http://www.w3.org/2000/svg", "rect");
    let sheets = [StyleSheet::parse("rect { display: block; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, rect).display, Display::Inline);
}

#[test]
fn resolves_custom_properties_and_fallbacks() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let span = element(&mut document, body, "span", &[]);
    let sheets = [StyleSheet::parse(
        "html { --brand: #123456; --space: 12px; } \
         p { color: var(--brand); margin-top: var(--space); } \
         span { color: var(--missing, rgb(0, 128, 0)); }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::rgb(0x12, 0x34, 0x56));
    assert_eq!(style(&tree, paragraph).margin.top.px(), 12.0);
    assert_eq!(style(&tree, span).color, Color::rgb(0, 128, 0));
}

#[test]
fn custom_properties_are_inherited_and_resolved_out_of_order() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let section = element(&mut document, body, "section", &[]);
    let paragraph = element(&mut document, section, "p", &[]);
    let sheets = [StyleSheet::parse(
        "section { color: var(--text); --text: #abcdef; } \
         p { --nested: var(--text); color: var(--nested, black); }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::rgb(0xab, 0xcd, 0xef));
}

#[test]
fn unresolved_custom_property_keeps_the_inherited_value() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "body { color: red; } p { color: var(--missing); }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::RED);
}

#[test]
fn custom_property_values_may_be_invalid_for_the_using_property() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "body { --bad: not-a-color; color: red; } p { color: var(--bad); }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::RED);
}

#[test]
fn important_var_references_beat_inline_styles() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(
        &mut document,
        body,
        "p",
        &[("style", "color: rgb(9, 9, 9)")],
    );
    let sheets = [StyleSheet::parse(
        "body { --brand: #010203; } p { color: var(--brand) !important; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::rgb(0x01, 0x02, 0x03));
}

#[test]
fn matches_root_and_child_pseudo_classes() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let first = element(&mut document, body, "div", &[]);
    let span = element(&mut document, first, "span", &[]);
    let second = element(&mut document, body, "div", &[]);
    let sheets = [StyleSheet::parse(
        ":root { color: rgb(1, 2, 3); } \
         div:first-child { background-color: red; } \
         div:last-child { background-color: blue; } \
         span:only-child { color: green; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, html).color, Color::rgb(1, 2, 3));
    assert_eq!(style(&tree, first).background_color, Color::RED);
    assert_eq!(style(&tree, second).background_color, Color::BLUE);
    assert_eq!(style(&tree, span).color, Color::GREEN);
    assert_ne!(style(&tree, first).background_color, Color::BLUE);
}

#[test]
fn matches_of_type_pseudo_classes() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let first = element(&mut document, body, "div", &[]);
    let middle = element(&mut document, body, "p", &[]);
    let last = element(&mut document, body, "div", &[]);
    let sheets = [StyleSheet::parse(
        "div:first-of-type { color: red; } \
         div:last-of-type { color: blue; } \
         p:first-of-type { color: green; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, first).color, Color::RED);
    assert_eq!(style(&tree, last).color, Color::BLUE);
    assert_eq!(style(&tree, middle).color, Color::GREEN);
}

#[test]
fn supports_negation_and_ignores_state_pseudo_classes() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let plain = element(&mut document, body, "p", &[]);
    let skipped = element(&mut document, body, "p", &[("class", "skip")]);
    let sheets = [StyleSheet::parse(
        "p:not(.skip) { color: red; } \
         p.skip:hover { color: blue; } \
         p.skip:not(:hover) { color: green; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, plain).color, Color::RED);
    assert_eq!(style(&tree, skipped).color, Color::GREEN);
}

#[test]
fn pseudo_class_specificity_counts_negated_selector() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[("class", "note")]);
    let sheets = [StyleSheet::parse(
        "p { color: red; } p:not(.missing) { color: green; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::GREEN);
}

#[test]
fn matches_is_and_where_pseudo_classes() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let section = element(&mut document, body, "section", &[("class", "dark")]);
    let paragraph = element(&mut document, section, "p", &[("class", "target")]);
    let span = element(&mut document, body, "span", &[]);
    let other = element(&mut document, body, "div", &[("class", "other")]);
    let plain = element(&mut document, body, "div", &[]);
    let sheets = [StyleSheet::parse(
        ":is(p, span) { color: red; } \
         :where(section .target) { background-color: blue; } \
         div:is(.missing, .other) { color: green; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::RED);
    assert_eq!(style(&tree, span).color, Color::RED);
    assert_eq!(style(&tree, paragraph).background_color, Color::BLUE);
    assert_eq!(style(&tree, other).color, Color::GREEN);
    assert_ne!(style(&tree, plain).color, Color::GREEN);
}

#[test]
fn is_takes_argument_specificity_and_where_is_zero() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(
        &mut document,
        body,
        "p",
        &[("class", "note"), ("id", "main")],
    );
    let sheets = [StyleSheet::parse(
        "p { color: red; } \
         :where(#main) { color: blue; } \
         :is(#main) { background-color: green; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::RED);
    assert_eq!(style(&tree, paragraph).background_color, Color::GREEN);
}

#[test]
fn is_ignores_invalid_selector_list_entries() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[("class", "note")]);
    let div = element(&mut document, body, "div", &[("class", "note")]);
    let sheets = [StyleSheet::parse(
        ":is(p, > .broken, .note) { color: red; } \
         :is(.missing, > .also-broken) { color: blue; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::RED);
    assert_eq!(style(&tree, div).color, Color::RED);
}

#[test]
fn matches_has_with_relative_combinators() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let direct = element(&mut document, body, "div", &[("class", "direct")]);
    let _child = element(&mut document, direct, "p", &[]);
    let nested = element(&mut document, body, "div", &[("class", "nested")]);
    let wrapper = element(&mut document, nested, "section", &[]);
    let _grandchild = element(&mut document, wrapper, "p", &[]);
    let anchor = element(&mut document, body, "div", &[("class", "anchor")]);
    let _next = element(&mut document, anchor, "span", &[]);
    let followed = element(&mut document, body, "div", &[("class", "followed")]);
    let _sibling = element(&mut document, followed, "p", &[]);
    let plain = element(&mut document, body, "div", &[]);
    let sheets = [StyleSheet::parse(
        "div:has(> p) { color: red; } \
         div:has(p) { background-color: blue; } \
         div:has(+ div) { border-width: 2px; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, direct).color, Color::RED);
    assert_ne!(style(&tree, nested).color, Color::RED);
    assert_eq!(style(&tree, nested).background_color, Color::BLUE);
    assert_ne!(style(&tree, plain).background_color, Color::BLUE);
    assert_eq!(style(&tree, anchor).border_width.top, 2.0);
    assert_ne!(style(&tree, plain).border_width.top, 2.0);
}

#[test]
fn has_takes_argument_specificity() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let container = element(&mut document, body, "div", &[]);
    let _child = element(&mut document, container, "span", &[("id", "main")]);
    let sheets = [StyleSheet::parse(
        "div { color: red; } \
         div:has(#main) { color: blue; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, container).color, Color::BLUE);
}

#[test]
fn matches_empty_pseudo_class() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let empty = element(&mut document, body, "div", &[("class", "target")]);
    let holder = element(&mut document, body, "div", &[]);
    let with_text = element(&mut document, holder, "span", &[("class", "target")]);
    text(&mut document, with_text, " ");
    let comment = document.create_comment("note");
    document
        .append_child(holder, comment)
        .expect("append comment");
    let with_comment = element(&mut document, holder, "span", &[("class", "target")]);
    document
        .append_child(with_comment, comment)
        .expect("move comment");
    let sheets = [StyleSheet::parse(".target:empty { color: red; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, empty).color, Color::RED);
    assert_eq!(style(&tree, with_text).color, Color::BLACK);
    assert_eq!(style(&tree, with_comment).color, Color::RED);
}

#[test]
fn matches_nth_child_formulas() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let items: Vec<NodeId> = (0..5)
        .map(|_| element(&mut document, body, "div", &[]))
        .collect();
    let sheets = [StyleSheet::parse(
        "div:nth-child(odd) { color: red; } \
         div:nth-child(2) { background-color: blue; } \
         div:nth-child(-n+2) { border-color: green; } \
         div:nth-last-child(1) { background-color: black; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, items[0]).color, Color::RED);
    assert_eq!(style(&tree, items[0]).border_color.top, Color::GREEN);
    assert_eq!(style(&tree, items[1]).background_color, Color::BLUE);
    assert_eq!(style(&tree, items[1]).border_color.top, Color::GREEN);
    assert_eq!(style(&tree, items[2]).color, Color::RED);
    assert_eq!(style(&tree, items[2]).border_color.top, Color::BLACK);
    assert_eq!(style(&tree, items[3]).color, Color::BLACK);
    assert_eq!(style(&tree, items[4]).color, Color::RED);
    assert_eq!(style(&tree, items[4]).background_color, Color::BLACK);
}

#[test]
fn matches_nth_of_type_formulas() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let div1 = element(&mut document, body, "div", &[]);
    let span1 = element(&mut document, body, "span", &[]);
    let div2 = element(&mut document, body, "div", &[]);
    let span2 = element(&mut document, body, "span", &[]);
    let div3 = element(&mut document, body, "div", &[]);
    let sheets = [StyleSheet::parse(
        "div:nth-of-type(2) { color: red; } \
         span:nth-last-of-type(1) { color: green; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, div1).color, Color::BLACK);
    assert_eq!(style(&tree, div2).color, Color::RED);
    assert_eq!(style(&tree, div3).color, Color::BLACK);
    assert_eq!(style(&tree, span1).color, Color::BLACK);
    assert_eq!(style(&tree, span2).color, Color::GREEN);
}

#[test]
fn parses_vertical_align_without_inheriting_it() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let middle = element(
        &mut document,
        body,
        "div",
        &[("style", "vertical-align: middle")],
    );
    let child = element(&mut document, middle, "span", &[]);
    let raised = element(
        &mut document,
        body,
        "p",
        &[("style", "vertical-align: 4px")],
    );
    let sheets = [StyleSheet::parse("sup { vertical-align: super; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, middle).vertical_align, VerticalAlign::Middle);
    assert_eq!(style(&tree, child).vertical_align, VerticalAlign::Baseline);
    assert_eq!(
        style(&tree, raised).vertical_align,
        VerticalAlign::Length(4.0)
    );
}

#[test]
fn parses_flex_container_properties_without_inheriting_them() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let flex = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;flex-direction:row-reverse;flex-wrap:wrap-reverse;\
             flex-grow:2;flex-shrink:3;gap:10px 20px;\
             justify-content:space-between;align-items:center",
        )],
    );
    let child = element(&mut document, flex, "span", &[]);

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, flex).display, Display::Flex);
    assert_eq!(style(&tree, flex).flex_direction, FlexDirection::RowReverse);
    assert_eq!(style(&tree, flex).flex_wrap, FlexWrap::WrapReverse);
    assert_eq!(style(&tree, flex).flex_grow, 2.0);
    assert_eq!(style(&tree, flex).flex_shrink, 3.0);
    assert_eq!(style(&tree, flex).row_gap, 10.0);
    assert_eq!(style(&tree, flex).column_gap, 20.0);
    assert_eq!(
        style(&tree, flex).justify_content,
        JustifyContent::SpaceBetween
    );
    assert_eq!(style(&tree, flex).align_items, AlignItems::Center);

    assert_eq!(style(&tree, child).flex_direction, FlexDirection::Row);
    assert_eq!(style(&tree, child).flex_wrap, FlexWrap::NoWrap);
    assert_eq!(style(&tree, child).flex_grow, 0.0);
    assert_eq!(style(&tree, child).flex_shrink, 1.0);
    assert_eq!(style(&tree, child).row_gap, 0.0);
    assert_eq!(style(&tree, child).column_gap, 0.0);
    assert_eq!(
        style(&tree, child).justify_content,
        JustifyContent::FlexStart
    );
    assert_eq!(style(&tree, child).align_items, AlignItems::Stretch);
}

#[test]
fn parses_single_and_longhand_gaps() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let both = element(&mut document, body, "div", &[("style", "gap:12px")]);
    let longhand = element(
        &mut document,
        body,
        "div",
        &[("style", "row-gap:4px;column-gap:6px")],
    );
    let normal = element(&mut document, body, "div", &[("style", "gap:normal")]);

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, both).row_gap, 12.0);
    assert_eq!(style(&tree, both).column_gap, 12.0);
    assert_eq!(style(&tree, longhand).row_gap, 4.0);
    assert_eq!(style(&tree, longhand).column_gap, 6.0);
    assert_eq!(style(&tree, normal).row_gap, 0.0);
    assert_eq!(style(&tree, normal).column_gap, 0.0);
}

#[test]
fn ignores_invalid_flex_factors() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let flex = element(
        &mut document,
        body,
        "div",
        &[("style", "flex-grow:-1;flex-shrink:-2")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, flex).flex_grow, 0.0);
    assert_eq!(style(&tree, flex).flex_shrink, 1.0);
}

#[test]
fn parses_flex_basis_and_the_flex_shorthand() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let longhand = element(&mut document, body, "div", &[("style", "flex-basis:120px")]);
    let grow = element(&mut document, body, "div", &[("style", "flex:1")]);
    let none = element(&mut document, body, "div", &[("style", "flex:none")]);
    let auto = element(&mut document, body, "div", &[("style", "flex:auto")]);
    let initial = element(&mut document, body, "div", &[("style", "flex:initial")]);
    let triple = element(&mut document, body, "div", &[("style", "flex:2 0 30px")]);
    let percent = element(&mut document, body, "div", &[("style", "flex:1 50%")]);
    let zero = element(&mut document, body, "div", &[("style", "flex:1 1 0")]);

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, longhand).flex_basis, Dimension::Px(120.0));
    assert_eq!(style(&tree, longhand).flex_grow, 0.0);
    assert_eq!(style(&tree, longhand).flex_shrink, 1.0);

    assert_eq!(style(&tree, grow).flex_grow, 1.0);
    assert_eq!(style(&tree, grow).flex_shrink, 1.0);
    assert_eq!(style(&tree, grow).flex_basis, Dimension::Percent(0.0));

    assert_eq!(style(&tree, none).flex_grow, 0.0);
    assert_eq!(style(&tree, none).flex_shrink, 0.0);
    assert_eq!(style(&tree, none).flex_basis, Dimension::Auto);

    assert_eq!(style(&tree, auto).flex_grow, 1.0);
    assert_eq!(style(&tree, auto).flex_shrink, 1.0);
    assert_eq!(style(&tree, auto).flex_basis, Dimension::Auto);

    assert_eq!(style(&tree, initial).flex_grow, 0.0);
    assert_eq!(style(&tree, initial).flex_shrink, 1.0);
    assert_eq!(style(&tree, initial).flex_basis, Dimension::Auto);

    assert_eq!(style(&tree, triple).flex_grow, 2.0);
    assert_eq!(style(&tree, triple).flex_shrink, 0.0);
    assert_eq!(style(&tree, triple).flex_basis, Dimension::Px(30.0));

    assert_eq!(style(&tree, percent).flex_grow, 1.0);
    assert_eq!(style(&tree, percent).flex_shrink, 1.0);
    assert_eq!(style(&tree, percent).flex_basis, Dimension::Percent(50.0));

    assert_eq!(style(&tree, zero).flex_grow, 1.0);
    assert_eq!(style(&tree, zero).flex_shrink, 1.0);
    assert_eq!(style(&tree, zero).flex_basis, Dimension::Px(0.0));
}

#[test]
fn ignores_invalid_flex_shorthands() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let negative = element(&mut document, body, "div", &[("style", "flex:1 -2")]);
    let negative_basis = element(&mut document, body, "div", &[("style", "flex-basis:-10px")]);
    let too_many = element(&mut document, body, "div", &[("style", "flex:1 2 3 4")]);

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, negative).flex_grow, 0.0);
    assert_eq!(style(&tree, negative).flex_shrink, 1.0);
    assert_eq!(style(&tree, negative).flex_basis, Dimension::Auto);
    assert_eq!(style(&tree, negative_basis).flex_basis, Dimension::Auto);
    assert_eq!(style(&tree, too_many).flex_grow, 0.0);
    assert_eq!(style(&tree, too_many).flex_basis, Dimension::Auto);
}

#[test]
fn parses_position_and_insets_without_inheriting_them() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let absolute = element(
        &mut document,
        body,
        "div",
        &[("style", "position:absolute;top:5px;left:10%;right:auto")],
    );
    let child = element(&mut document, absolute, "span", &[]);

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, absolute).position, Position::Absolute);
    assert_eq!(style(&tree, absolute).top, Dimension::Px(5.0));
    assert_eq!(style(&tree, absolute).left, Dimension::Percent(10.0));
    assert_eq!(style(&tree, absolute).right, Dimension::Auto);

    assert_eq!(style(&tree, child).position, Position::Static);
    assert_eq!(style(&tree, child).top, Dimension::Auto);
    assert_eq!(style(&tree, child).left, Dimension::Auto);
}

#[test]
fn parses_sticky_position() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let sticky = element(
        &mut document,
        body,
        "div",
        &[("style", "position:sticky;top:12px;bottom:5%")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, sticky).position, Position::Sticky);
    assert_eq!(style(&tree, sticky).top, Dimension::Px(12.0));
    assert_eq!(style(&tree, sticky).bottom, Dimension::Percent(5.0));
    assert!(!style(&tree, sticky).position.is_out_of_flow());
    assert!(style(&tree, sticky).position.is_positioned());
}

#[test]
fn parses_text_indent() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let px = element(&mut document, body, "div", &[("style", "text-indent:24px")]);
    let percent = element(&mut document, body, "div", &[("style", "text-indent:10%")]);

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, px).text_indent, Dimension::Px(24.0));
    assert_eq!(style(&tree, percent).text_indent, Dimension::Percent(10.0));
}

#[test]
fn parses_word_spacing() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let spaced = element(&mut document, body, "div", &[("style", "word-spacing:4px")]);
    let normal = element(
        &mut document,
        body,
        "div",
        &[("style", "word-spacing:normal")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, spaced).word_spacing, 4.0);
    assert_eq!(style(&tree, normal).word_spacing, 0.0);
}

#[test]
fn parses_overflow_wrap_and_word_break() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let anywhere = element(
        &mut document,
        body,
        "div",
        &[("style", "overflow-wrap:anywhere")],
    );
    let word_wrap = element(
        &mut document,
        body,
        "div",
        &[("style", "word-wrap:break-word")],
    );
    let break_all = element(
        &mut document,
        body,
        "div",
        &[("style", "word-break:break-all")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, anywhere).overflow_wrap, OverflowWrap::Anywhere);
    assert_eq!(
        style(&tree, word_wrap).overflow_wrap,
        OverflowWrap::BreakWord
    );
    assert_eq!(
        style(&tree, break_all).overflow_wrap,
        OverflowWrap::BreakAll
    );
}

#[test]
fn parses_inset_shorthand() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let one = element(&mut document, body, "div", &[("style", "inset:10px")]);
    let two = element(&mut document, body, "div", &[("style", "inset:1px 2%")]);
    let four = element(
        &mut document,
        body,
        "div",
        &[("style", "inset:1px 2px 3px 4px")],
    );

    let tree = StyleTree::compute(&document, &[]);

    let one = style(&tree, one);
    assert_eq!(one.top, Dimension::Px(10.0));
    assert_eq!(one.right, Dimension::Px(10.0));
    assert_eq!(one.bottom, Dimension::Px(10.0));
    assert_eq!(one.left, Dimension::Px(10.0));

    let two = style(&tree, two);
    assert_eq!(two.top, Dimension::Px(1.0));
    assert_eq!(two.right, Dimension::Percent(2.0));
    assert_eq!(two.bottom, Dimension::Px(1.0));
    assert_eq!(two.left, Dimension::Percent(2.0));

    let four = style(&tree, four);
    assert_eq!(four.top, Dimension::Px(1.0));
    assert_eq!(four.right, Dimension::Px(2.0));
    assert_eq!(four.bottom, Dimension::Px(3.0));
    assert_eq!(four.left, Dimension::Px(4.0));
}

#[test]
fn parses_column_flex_directions() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let column = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;flex-direction:column")],
    );
    let reverse = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;flex-direction:column-reverse")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, column).display, Display::Flex);
    assert_eq!(style(&tree, column).flex_direction, FlexDirection::Column);
    assert_eq!(
        style(&tree, reverse).flex_direction,
        FlexDirection::ColumnReverse
    );
}

#[test]
fn parses_align_self_without_inheriting_it() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;align-items:flex-start")],
    );
    let centered = element(
        &mut document,
        container,
        "div",
        &[("style", "align-self:center")],
    );
    let grandchild = element(&mut document, centered, "span", &[]);
    let automatic = element(
        &mut document,
        container,
        "div",
        &[("style", "align-self:auto")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, container).align_items, AlignItems::FlexStart);
    assert_eq!(style(&tree, container).align_self, AlignSelf::Auto);
    assert_eq!(style(&tree, centered).align_self, AlignSelf::Center);
    assert_eq!(style(&tree, grandchild).align_self, AlignSelf::Auto);
    assert_eq!(style(&tree, automatic).align_self, AlignSelf::Auto);
}

#[test]
fn parses_justify_items_and_justify_self() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[("style", "display:grid;justify-items:center")],
    );
    let ended = element(&mut document, grid, "div", &[("style", "justify-self:end")]);
    let keyed = element(
        &mut document,
        grid,
        "div",
        &[("style", "justify-self:left")],
    );
    let automatic = element(
        &mut document,
        grid,
        "div",
        &[("style", "justify-self:auto")],
    );
    let normal = element(
        &mut document,
        body,
        "div",
        &[("style", "justify-items:normal")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, grid).justify_items, AlignItems::Center);
    assert_eq!(style(&tree, grid).justify_self, AlignSelf::Auto);
    assert_eq!(style(&tree, ended).justify_self, AlignSelf::FlexEnd);
    assert_eq!(style(&tree, keyed).justify_self, AlignSelf::FlexStart);
    assert_eq!(style(&tree, automatic).justify_self, AlignSelf::Auto);
    assert_eq!(style(&tree, normal).justify_items, AlignItems::Stretch);
}

#[test]
fn parses_order_without_inheriting_it() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let container = element(&mut document, body, "div", &[("style", "display:flex")]);
    let first = element(&mut document, container, "div", &[("style", "order:-1")]);
    let second = element(&mut document, container, "div", &[]);
    let grandchild = element(&mut document, first, "span", &[]);
    let invalid = element(&mut document, container, "div", &[("style", "order:1.5")]);

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, first).order, -1);
    assert_eq!(style(&tree, container).order, 0);
    assert_eq!(style(&tree, second).order, 0);
    assert_eq!(style(&tree, grandchild).order, 0);
    assert_eq!(style(&tree, invalid).order, 0);
}

#[test]
fn keeps_rules_nested_inside_layer_and_supports_blocks() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let div = element(&mut document, body, "div", &[]);

    let sheets = [StyleSheet::parse(
        "@layer base { div { color: rgb(255, 0, 0); } }\n\
         @supports (display: grid) { div { background-color: rgb(0, 0, 255); } }",
    )];
    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, div).color, Color::rgb(255, 0, 0));
    assert_eq!(style(&tree, div).background_color, Color::rgb(0, 0, 255));
}

#[test]
fn preserves_media_conditions_inside_layer_blocks() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let div = element(&mut document, body, "div", &[]);

    let sheets = [StyleSheet::parse(
        "@layer components { @media (min-width: 900px) { div { color: rgb(1, 2, 3); } } @media (max-width: 900px) { div { color: rgb(4, 5, 6); } } }",
    )];
    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, div).color, Color::rgb(4, 5, 6));
}

#[test]
fn ignores_layer_statements_without_dropping_following_rules() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let div = element(&mut document, body, "div", &[]);

    let sheets = [StyleSheet::parse(
        "@layer theme, base, components;\nbody { color: rgb(10, 20, 30); }\ndiv { background-color: rgb(1, 2, 3); }",
    )];
    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, body).color, Color::rgb(10, 20, 30));
    assert_eq!(style(&tree, div).background_color, Color::rgb(1, 2, 3));
}

#[test]
fn parses_calc_dimensions_and_pixel_lengths() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let sized = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:calc(50% + 20px);height:calc(100px - 2 * 20px);margin-left:calc(7px + 3px);padding:calc(2px * 3);max-width:calc(75% - 5px)",
        )],
    );
    let invalid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "padding:calc(50% + 2px);margin-top:calc(1px * 2px)",
        )],
    );

    let tree = StyleTree::compute(&document, &[]);
    let computed = style(&tree, sized);

    assert_eq!(
        computed.width,
        Dimension::Calc(CalcLength {
            px: 20.0,
            percent: 50.0
        })
    );
    assert_eq!(computed.height, Dimension::Px(60.0));
    assert_eq!(computed.margin.left, MarginValue::Px(10.0));
    assert_eq!(computed.padding.left.resolve(0.0), Some(6.0));
    assert_eq!(
        computed.max_width,
        Dimension::Calc(CalcLength {
            px: -5.0,
            percent: 75.0
        })
    );

    let computed = style(&tree, invalid);
    assert_eq!(
        computed.padding.left,
        Dimension::Calc(CalcLength {
            px: 2.0,
            percent: 50.0
        })
    );
    assert_eq!(computed.margin.top, MarginValue::Px(0.0));
}

#[test]
fn accepts_nested_parentheses_in_calc() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let sized = element(
        &mut document,
        body,
        "div",
        &[("style", "height:calc((100px - (2 * 20px)) / 2)")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, sized).height, Dimension::Px(30.0));
}

#[test]
fn resolves_rem_units_in_calc_and_variables() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let sized = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "--spacing:0.25rem;width:calc(100% - 2rem);padding:calc(var(--spacing) * 3);margin-left:calc(1rem + 8px);margin-right:var(--spacing)",
        )],
    );

    let tree = StyleTree::compute(&document, &[]);
    let computed = style(&tree, sized);

    assert_eq!(
        computed.width,
        Dimension::Calc(CalcLength {
            px: -32.0,
            percent: 100.0
        })
    );
    assert_eq!(computed.padding.left.resolve(0.0), Some(12.0));
    assert_eq!(computed.margin.left, MarginValue::Px(24.0));
    assert_eq!(computed.margin.right, MarginValue::Px(4.0));
}

#[test]
fn uses_the_root_font_size_for_rem_lengths() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "font-size:20px")]);
    let body = element(&mut document, html, "body", &[]);
    let sized = element(
        &mut document,
        body,
        "div",
        &[("style", "padding:1rem;margin:calc(2rem - 4px)")],
    );

    let tree = StyleTree::compute(&document, &[]);
    let computed = style(&tree, sized);

    assert_eq!(computed.padding.top.resolve(0.0), Some(20.0));
    assert_eq!(computed.margin.top, MarginValue::Px(36.0));
}

#[test]
fn parses_min_max_and_clamp() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let sized = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:min(50%, 300px);max-width:clamp(10rem, 50%, 640px);padding:clamp(0px, 2rem, 8px);height:max(20px, 25%)",
        )],
    );

    let tree = StyleTree::compute(&document, &[]);
    let computed = style(&tree, sized);

    assert_eq!(
        computed.width,
        Dimension::Math {
            op: nav_css::MathOp::Min,
            args: [
                CalcLength {
                    px: 0.0,
                    percent: 50.0
                },
                CalcLength {
                    px: 300.0,
                    percent: 0.0
                },
                CalcLength::default(),
                CalcLength::default(),
            ],
            count: 2,
        }
    );
    assert_eq!(computed.width.resolve(800.0), Some(300.0));
    assert_eq!(computed.max_width.resolve(800.0), Some(400.0));
    assert_eq!(computed.padding.top.resolve(0.0), Some(8.0));
    assert_eq!(computed.height.resolve(800.0), Some(200.0));
}

#[test]
fn parses_nested_math_functions_and_rejects_bad_arguments() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let sized = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:min(calc(50% + 10px), 300px);height:clamp(10px, 2rem, 8px);max-width:clamp(1px, 2px)",
        )],
    );
    let invalid = element(
        &mut document,
        body,
        "div",
        &[("style", "padding:min(10px, 2em)")],
    );

    let tree = StyleTree::compute(&document, &[]);
    let computed = style(&tree, sized);

    match computed.width {
        Dimension::Math { op, args, count } => {
            assert_eq!(op, nav_css::MathOp::Min);
            assert_eq!(count, 2);
            assert_eq!(
                args[0],
                CalcLength {
                    px: 10.0,
                    percent: 50.0
                }
            );
        }
        other => panic!("unexpected width: {other:?}"),
    }
    assert_eq!(computed.height, Dimension::Px(10.0));
    assert_eq!(computed.max_width, Dimension::Auto);
    assert_eq!(style(&tree, invalid).padding, Padding::ZERO);
}

#[test]
fn resolves_min_and_max_to_pixels_when_all_arguments_share_a_unit() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let sized = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:min(30%, 20%);max-width:max(120px, 10vw);height:clamp(10px, 4rem, 80px)",
        )],
    );

    let tree = StyleTree::compute(&document, &[]);
    let computed = style(&tree, sized);

    assert_eq!(computed.width, Dimension::Percent(20.0));
    assert_eq!(computed.height, Dimension::Px(64.0));
    assert_eq!(computed.max_width, Dimension::Auto);
}

#[test]
fn parses_grid_templates_and_spans() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;grid-template-columns:repeat(2, 100px) 1fr minmax(0, 2fr);grid-template-rows:10% auto;grid-column:span 2;grid-row:span 3",
        )],
    );
    let fallback = element(
        &mut document,
        body,
        "div",
        &[("style", "grid-template-columns:10em;grid-column:1 / -1")],
    );

    let tree = StyleTree::compute(&document, &[]);
    let computed = style(&tree, grid);

    assert_eq!(computed.display, Display::Grid);
    assert_eq!(
        computed.grid_template_columns,
        vec![
            TrackSize::Px(100.0),
            TrackSize::Px(100.0),
            TrackSize::Fr(1.0),
            TrackSize::MinMax {
                min: TrackBreadth::Px(0.0),
                max: TrackBreadth::Fr(2.0),
            }
        ]
    );
    assert_eq!(
        computed.grid_template_rows,
        vec![TrackSize::Percent(10.0), TrackSize::Auto]
    );
    assert_eq!(computed.grid_column_span, 2);
    assert_eq!(computed.grid_row_span, 3);

    let computed = style(&tree, fallback);
    assert!(computed.grid_template_columns.is_empty());
    assert_eq!(computed.grid_column_start, Some(1));
    assert_eq!(computed.grid_column_end, Some(-1));
    assert_eq!(computed.grid_column_span, 1);
}

#[test]
fn parses_grid_fit_content_track() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;grid-template-columns:fit-content(200px) 1fr",
        )],
    );
    let tree = StyleTree::compute(&document, &[]);
    let style = style(&tree, grid);
    assert_eq!(
        style.grid_template_columns,
        vec![
            TrackSize::MinMax {
                min: TrackBreadth::Auto,
                max: TrackBreadth::Px(200.0),
            },
            TrackSize::Fr(1.0),
        ]
    );
}

#[test]
fn parses_grid_template_shorthand_with_rem_and_areas() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "grid-template:min-content 1fr min-content/12.25rem minmax(0,1fr)",
        )],
    );
    let named = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "grid-template:\"side main\" 1fr \"footer footer\" auto/8rem minmax(0,1fr)",
        )],
    );

    let tree = StyleTree::compute(&document, &[]);

    let computed = style(&tree, grid);
    assert_eq!(
        computed.grid_template_rows,
        vec![TrackSize::Auto, TrackSize::Fr(1.0), TrackSize::Auto]
    );
    assert_eq!(
        computed.grid_template_columns,
        vec![
            TrackSize::Px(196.0),
            TrackSize::MinMax {
                min: TrackBreadth::Px(0.0),
                max: TrackBreadth::Fr(1.0),
            }
        ]
    );

    let computed = style(&tree, named);
    assert_eq!(
        computed.grid_template_rows,
        vec![TrackSize::Fr(1.0), TrackSize::Auto]
    );
    assert_eq!(
        computed.grid_template_columns,
        vec![
            TrackSize::Px(128.0),
            TrackSize::MinMax {
                min: TrackBreadth::Px(0.0),
                max: TrackBreadth::Fr(1.0),
            }
        ]
    );
    assert_eq!(
        computed.grid_template_areas,
        vec![
            vec![Box::<str>::from("side"), Box::<str>::from("main")],
            vec![Box::<str>::from("footer"), Box::<str>::from("footer")],
        ]
    );
}

#[test]
fn parses_grid_line_placement_and_spans() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[("style", "grid-column:2 / span 3;grid-row:span 2 / 5")],
    );

    let tree = StyleTree::compute(&document, &[]);
    let computed = style(&tree, grid);

    assert_eq!(computed.grid_column_start, Some(2));
    assert_eq!(computed.grid_column_end, None);
    assert_eq!(computed.grid_column_span, 3);
    assert_eq!(computed.grid_row_start, None);
    assert_eq!(computed.grid_row_end, Some(5));
    assert_eq!(computed.grid_row_span, 2);
}

#[test]
fn parses_grid_area_shorthand() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let pinned = element(
        &mut document,
        body,
        "div",
        &[("style", "grid-area:1 / 2 / 3 / -1")],
    );
    let corner = element(&mut document, body, "div", &[("style", "grid-area:1/1")]);
    let named = element(&mut document, body, "div", &[("style", "grid-area:header")]);

    let tree = StyleTree::compute(&document, &[]);

    let computed = style(&tree, pinned);
    assert_eq!(computed.grid_row_start, Some(1));
    assert_eq!(computed.grid_row_end, Some(3));
    assert_eq!(computed.grid_column_start, Some(2));
    assert_eq!(computed.grid_column_end, Some(-1));

    let computed = style(&tree, corner);
    assert_eq!(computed.grid_row_start, Some(1));
    assert_eq!(computed.grid_row_end, None);
    assert_eq!(computed.grid_column_start, Some(1));
    assert_eq!(computed.grid_column_end, None);

    // A lone custom identifier names a `grid-template-areas` area.
    let computed = style(&tree, named);
    assert_eq!(computed.grid_area_name.as_deref(), Some("header"));
    assert_eq!(computed.grid_row_start, None);
    assert_eq!(computed.grid_column_start, None);
}

#[test]
fn parses_grid_template_areas() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "grid-template-areas:\"header header\" \"sidebar main\" \"footer footer\";grid-template-columns:100px 1fr",
        )],
    );
    let cleared = element(
        &mut document,
        body,
        "div",
        &[("style", "grid-template-areas:none")],
    );
    let invalid = element(
        &mut document,
        body,
        "div",
        &[("style", "grid-template-areas:\"a b\" \"c\"")],
    );

    let tree = StyleTree::compute(&document, &[]);
    let computed = style(&tree, grid);
    assert_eq!(
        computed.grid_template_areas,
        vec![
            vec![Box::<str>::from("header"), Box::<str>::from("header")],
            vec![Box::<str>::from("sidebar"), Box::<str>::from("main")],
            vec![Box::<str>::from("footer"), Box::<str>::from("footer")],
        ]
    );

    assert!(style(&tree, cleared).grid_template_areas.is_empty());
    // Rows of unequal length make the declaration invalid.
    assert!(style(&tree, invalid).grid_template_areas.is_empty());
}

#[test]
fn parses_row_and_dense_grid_auto_flow() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let row = element(
        &mut document,
        body,
        "div",
        &[("style", "grid-auto-flow:row")],
    );
    let dense = element(
        &mut document,
        body,
        "div",
        &[("style", "grid-auto-flow:dense")],
    );
    let both = element(
        &mut document,
        body,
        "div",
        &[("style", "grid-auto-flow:dense row")],
    );
    let column = element(
        &mut document,
        body,
        "div",
        &[("style", "grid-auto-flow:column")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, row).grid_auto_flow, GridAutoFlow::Row);
    assert_eq!(style(&tree, dense).grid_auto_flow, GridAutoFlow::RowDense);
    assert_eq!(style(&tree, both).grid_auto_flow, GridAutoFlow::RowDense);
    // Column flow is not implemented; the declaration is dropped.
    assert_eq!(style(&tree, column).grid_auto_flow, GridAutoFlow::Row);
}

#[test]
fn parses_math_lengths_in_grid_tracks() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let math = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "grid-template-columns:minmax(min(100%, 300px), 1fr) clamp(250px, 27%, 450px) calc(50% - 10px)",
        )],
    );

    let tree = StyleTree::compute(&document, &[]);
    let tracks = &style(&tree, math).grid_template_columns;
    assert_eq!(tracks.len(), 3);

    match &tracks[0] {
        TrackSize::MinMax {
            min: TrackBreadth::Length(min),
            max: TrackBreadth::Fr(1.0),
        } => {
            assert_eq!(min.resolve(400.0), Some(300.0));
            assert_eq!(min.resolve(200.0), Some(200.0));
        }
        other => panic!("unexpected first track: {other:?}"),
    }

    match &tracks[1] {
        TrackSize::Length(value) => {
            let resolved = value.resolve(1000.0).expect("definite clamp");
            assert!((resolved - 270.0).abs() < 0.01);
        }
        other => panic!("unexpected second track: {other:?}"),
    }

    match &tracks[2] {
        TrackSize::Length(value) => {
            let resolved = value.resolve(100.0).expect("definite calc");
            assert!((resolved - 40.0).abs() < 0.01);
        }
        other => panic!("unexpected third track: {other:?}"),
    }
}

#[test]
fn parses_auto_repeat_and_minmax_tracks() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let auto_fill = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "grid-template-columns:repeat(auto-fill, minmax(120px, 1fr))",
        )],
    );
    let auto_fit = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "grid-template-rows:repeat(auto-fit, minmax(40px, 80px))",
        )],
    );

    let tree = StyleTree::compute(&document, &[]);
    let computed = style(&tree, auto_fill);
    assert_eq!(
        computed.grid_template_columns,
        vec![TrackSize::Repeat {
            auto_fit: false,
            tracks: vec![TrackSize::MinMax {
                min: TrackBreadth::Px(120.0),
                max: TrackBreadth::Fr(1.0),
            }],
        }]
    );

    let computed = style(&tree, auto_fit);
    assert_eq!(
        computed.grid_template_rows,
        vec![TrackSize::Repeat {
            auto_fit: true,
            tracks: vec![TrackSize::MinMax {
                min: TrackBreadth::Px(40.0),
                max: TrackBreadth::Px(80.0),
            }],
        }]
    );
}

#[test]
fn resolves_rem_units_in_grid_templates() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "--track:2rem;grid-template-columns:repeat(2, var(--track)) minmax(0, 1fr)",
        )],
    );

    let tree = StyleTree::compute(&document, &[]);
    let computed = style(&tree, grid);

    assert_eq!(
        computed.grid_template_columns,
        vec![
            TrackSize::Px(32.0),
            TrackSize::Px(32.0),
            TrackSize::MinMax {
                min: TrackBreadth::Px(0.0),
                max: TrackBreadth::Fr(1.0),
            }
        ]
    );
}

#[test]
fn resolves_math_functions_inside_grid_tracks_via_var() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "--w:120px;grid-template-columns:repeat(auto-fill, minmax(min(100%, var(--w)), 1fr))",
        )],
    );

    let tree = StyleTree::compute(&document, &[]);
    let computed = style(&tree, grid);

    let [TrackSize::Repeat { tracks, .. }] = computed.grid_template_columns.as_slice() else {
        panic!("unexpected tracks: {:?}", computed.grid_template_columns);
    };
    let [
        TrackSize::MinMax {
            min: TrackBreadth::Length(min),
            max: TrackBreadth::Fr(1.0),
        },
    ] = tracks.as_slice()
    else {
        panic!("unexpected repeated tracks: {tracks:?}");
    };
    assert_eq!(min.resolve(400.0), Some(120.0));
    assert_eq!(min.resolve(80.0), Some(80.0));
}

#[test]
fn inherited_custom_properties_resolve_in_the_inheriting_scope() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let section = element(&mut document, body, "section", &[]);
    let paragraph = element(&mut document, section, "p", &[]);
    let sheets = [StyleSheet::parse(
        "body { --size: 1px; --space: var(--size); } \
         section { --size: 2px; } \
         p { margin-top: var(--space); }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).margin.top.px(), 2.0);
}

#[test]
fn layered_custom_properties_keep_inherited_values() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let sheets = [StyleSheet::parse(
        "body { --a: 1px; --b: 2px; --c: 3px; } \
         p { --a: 10px; --b: 20px; \
             margin: var(--a) var(--b) var(--c) var(--a); }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    let margin = style(&tree, paragraph).margin;
    assert_eq!(margin.top.px(), 10.0);
    assert_eq!(margin.right.px(), 20.0);
    assert_eq!(margin.bottom.px(), 3.0);
    assert_eq!(margin.left.px(), 10.0);
}

#[test]
fn resolves_letter_spacing_against_the_computed_font_size() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("class", "root")]);
    let body = element(&mut document, html, "body", &[]);
    let child = element(&mut document, body, "div", &[("class", "child")]);
    let sheets = [StyleSheet::parse(
        ".root { font-size: 20px; letter-spacing: 0.1em; } \
         .child { font-size: 10px; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, html).letter_spacing, 2.0);
    // The computed length is inherited unchanged, even through a font-size change.
    assert_eq!(style(&tree, child).letter_spacing, 2.0);
}

#[test]
fn parses_text_transform_and_inherits_it() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[("class", "upper")]);
    let child = element(&mut document, body, "span", &[]);
    let sheets = [StyleSheet::parse(".upper { text-transform: uppercase; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, body).text_transform, TextTransform::Uppercase);
    assert_eq!(style(&tree, child).text_transform, TextTransform::Uppercase);
}

#[test]
fn parses_combined_text_decoration_without_inheriting_it() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let parent = element(&mut document, body, "div", &[("class", "decorated")]);
    let child = element(&mut document, parent, "span", &[]);
    let sheets = [StyleSheet::parse(
        ".decorated { text-decoration: underline line-through #ff0000; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    let decoration = style(&tree, parent).text_decoration;
    assert!(decoration.underline);
    assert!(decoration.line_through);
    assert!(!decoration.overline);
    assert_eq!(style(&tree, child).text_decoration, TextDecoration::NONE);
}

#[test]
fn parses_outline_shorthand_and_offset() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let outlined = element(&mut document, body, "div", &[("class", "outlined")]);
    let sheets = [StyleSheet::parse(
        ".outlined { outline: 3px solid #ffffff; outline-offset: 4px; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);

    let outline = style(&tree, outlined);
    assert_eq!(outline.outline_width, 3.0);
    assert_eq!(outline.outline_style, BorderStyle::Solid);
    assert_eq!(outline.outline_color, Color::rgb(255, 255, 255));
    assert_eq!(outline.outline_offset, 4.0);
}

#[test]
fn parses_font_style_and_inherits_it() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[("class", "slanted")]);
    let child = element(&mut document, body, "span", &[]);
    let sheets = [StyleSheet::parse(".slanted { font-style: italic; }")];

    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, body).font_style, FontStyle::Italic);
    assert_eq!(style(&tree, child).font_style, FontStyle::Italic);
    assert_eq!(style(&tree, root).font_style, FontStyle::Normal);
}

#[test]
fn parses_webkit_line_clamp_and_legacy_box_display() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let div = element(&mut document, body, "div", &[("class", "title")]);
    let sheets = [StyleSheet::parse(
        ".title { width: 100%; overflow: hidden; display: block; \
         display: box; display: -webkit-box; -webkit-box-orient: vertical; \
         -webkit-line-clamp: 2; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);
    let div_style = style(&tree, div);
    // `-webkit-box` is treated as a block so its descendants are blockified,
    // and the vendor-prefixed properties must not discard the whole rule.
    assert_eq!(div_style.display, Display::Block);
    assert_eq!(div_style.line_clamp, Some(2));
}

#[test]
fn line_clamp_none_clears_the_limit() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let div = element(&mut document, body, "div", &[]);
    let sheets = [StyleSheet::parse(
        "div { -webkit-line-clamp: 3; line-clamp: none; }",
    )];

    let tree = StyleTree::compute(&document, &sheets);
    assert_eq!(style(&tree, div).line_clamp, None);
}

#[test]
fn compiles_multiple_sheets_into_one_program() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let program = StyleProgram::from_stylesheets(vec![
        StyleSheet::parse("p { color: red; }"),
        StyleSheet::parse("p { color: blue; }"),
    ]);

    assert_eq!(program.source_count(), 2);

    let tree = StyleTree::compute_with_program(&document, &program, 800.0);
    // Author sheets keep their document order, so the later rule wins the tie.
    assert_eq!(style(&tree, paragraph).color, Color::BLUE);
}

#[test]
fn reuses_a_style_program_across_viewports() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let program = StyleProgram::from_stylesheets(vec![StyleSheet::parse(
        "p { color: blue; } \
         @media (min-width: 600px) { p { color: rgb(1, 2, 3); } }",
    )]);

    let wide = StyleTree::compute_with_program(&document, &program, 800.0);
    assert_eq!(style(&wide, paragraph).color, Color::rgb(1, 2, 3));

    // The same compiled rules are reused; only the media conditions are
    // evaluated again for the narrower viewport.
    let narrow = StyleTree::compute_with_program(&document, &program, 400.0);
    assert_eq!(style(&narrow, paragraph).color, Color::BLUE);
}

#[test]
fn deduplicates_equal_computed_styles() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let first = element(&mut document, body, "div", &[("class", "card")]);
    let second = element(&mut document, body, "div", &[("class", "card")]);
    let span = element(&mut document, body, "span", &[("class", "card")]);

    let tree = StyleTree::compute(
        &document,
        &[StyleSheet::parse("div { color: red; height: 10px; }")],
    );

    assert!(std::ptr::eq(style(&tree, first), style(&tree, second)));
    assert!(!std::ptr::eq(style(&tree, first), style(&tree, span)));
    assert!(tree.unique_style_count() < document.node_count());
}

#[test]
fn custom_properties_take_part_in_style_deduplication() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let first = element(&mut document, body, "div", &[("class", "one")]);
    let second = element(&mut document, body, "div", &[("class", "two")]);
    let first_child = element(&mut document, first, "p", &[]);
    let second_child = element(&mut document, second, "p", &[]);

    let tree = StyleTree::compute(
        &document,
        &[StyleSheet::parse(
            "div { --accent: red; } \
             .two { --accent: blue; } \
             p { color: var(--accent); }",
        )],
    );

    // The two divs have the same visual fields but different custom-property
    // tables; sharing them would make the children inherit the wrong variable.
    assert!(!std::ptr::eq(style(&tree, first), style(&tree, second)));
    assert_eq!(style(&tree, first_child).color, Color::RED);
    assert_eq!(style(&tree, second_child).color, Color::BLUE);
}

#[test]
fn matches_before_and_after_selectors_separately() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);

    let sheets = [StyleSheet::parse(
        "p { color: green; } \
         p::before { content: \"[\"; color: red; } \
         p:after { content: \"]\"; color: blue; }",
    )];
    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).color, Color::rgb(0, 128, 0));
    assert_eq!(style(&tree, paragraph).content, None);
    assert!(style(&tree, paragraph).pseudo_element);

    let before = tree
        .pseudo(paragraph, PseudoElement::Before)
        .expect("::before style");
    assert_eq!(before.content.as_deref(), Some("["));
    assert_eq!(before.color, Color::rgb(255, 0, 0));

    let after = tree
        .pseudo(paragraph, PseudoElement::After)
        .expect("::after style");
    assert_eq!(after.content.as_deref(), Some("]"));
    assert_eq!(after.color, Color::rgb(0, 0, 255));
}

#[test]
fn pseudo_element_selectors_contribute_type_specificity() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);

    let sheets = [StyleSheet::parse(
        "p::before { content: \"x\"; color: red; } \
         *::before { color: blue; }",
    )];
    let tree = StyleTree::compute(&document, &sheets);

    let before = tree
        .pseudo(paragraph, PseudoElement::Before)
        .expect("::before style");
    assert_eq!(before.color, Color::rgb(255, 0, 0));
}

#[test]
fn unsupported_pseudo_elements_never_generate_styles() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);

    let sheets = [StyleSheet::parse(
        "p::first-line { content: \"x\"; color: red; }",
    )];
    let tree = StyleTree::compute(&document, &sheets);

    assert!(!style(&tree, paragraph).pseudo_element);
    assert_eq!(tree.pseudo(paragraph, PseudoElement::Before), None);
    assert_eq!(tree.pseudo(paragraph, PseudoElement::After), None);
}

#[test]
fn inline_styles_do_not_apply_to_pseudo_elements() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let paragraph = element(
        &mut document,
        body,
        "p",
        &[("style", "content: \"inline\"; color: green")],
    );

    let sheets = [StyleSheet::parse("p::before { color: red; }")];
    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(style(&tree, paragraph).content.as_deref(), Some("inline"));
    let before = tree
        .pseudo(paragraph, PseudoElement::Before)
        .expect("::before style");
    assert_eq!(before.content, None);
    assert_eq!(before.color, Color::rgb(255, 0, 0));
}

#[test]
fn evaluates_media_queries_for_pseudo_element_styles() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);

    let sheets = [StyleSheet::parse(
        "@media (min-width: 600px) { p::before { content: \"wide\"; } } \
         @media (max-width: 599px) { p::before { content: \"narrow\"; } }",
    )];

    let narrow = StyleTree::compute_with_viewport(&document, &sheets, 400.0);
    assert_eq!(
        narrow
            .pseudo(paragraph, PseudoElement::Before)
            .expect("narrow ::before")
            .content
            .as_deref(),
        Some("narrow")
    );

    let wide = StyleTree::compute_with_viewport(&document, &sheets, 600.0);
    assert_eq!(
        wide.pseudo(paragraph, PseudoElement::Before)
            .expect("wide ::before")
            .content
            .as_deref(),
        Some("wide")
    );
}

#[test]
fn resolves_attributes_in_generated_content() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let paragraph = element(
        &mut document,
        body,
        "p",
        &[("data-label", "Hello"), ("data-missing-note", "")],
    );

    let sheets = [StyleSheet::parse(
        "p::before { content: \"[\" attr(data-label) \"] \" attr(absent) attr(data-missing-note); }",
    )];
    let tree = StyleTree::compute(&document, &sheets);
    let before = tree
        .pseudo(paragraph, PseudoElement::Before)
        .expect("::before style");
    assert_eq!(before.content.as_deref(), Some("[Hello] "));
    assert_eq!(before.content_image, None);
}

#[test]
fn increments_counters_in_document_order() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let list = element(&mut document, body, "ol", &[]);
    let items: Vec<_> = (0..3)
        .map(|_| {
            let item = element(&mut document, list, "li", &[]);
            // The text child inherits the li style but must not increment the
            // counter a second time.
            text(&mut document, item, "item");
            item
        })
        .collect();

    let sheets = [StyleSheet::parse(
        "ol { counter-reset: item; } \
         li { counter-increment: item; } \
         li::before { content: counter(item) \". \"; }",
    )];
    let tree = StyleTree::compute(&document, &sheets);
    for (index, item) in items.iter().enumerate() {
        let before = tree
            .pseudo(*item, PseudoElement::Before)
            .expect("::before style");
        let expected = format!("{}. ", index + 1);
        assert_eq!(before.content.as_deref(), Some(expected.as_str()));
    }
}

#[test]
fn nested_counters_and_after_generation() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let container = element(&mut document, body, "div", &[]);
    element(&mut document, container, "span", &[]);
    let outer_list = element(&mut document, container, "ol", &[]);
    let outer_item = element(&mut document, outer_list, "li", &[]);
    let inner_list = element(&mut document, outer_item, "ol", &[]);
    let inner_item = element(&mut document, inner_list, "li", &[]);

    let sheets = [StyleSheet::parse(
        "div { counter-reset: steps; } \
         span { counter-increment: steps; } \
         div::before { content: counter(steps); } \
         div::after { content: counter(steps); } \
         ol { counter-reset: section; } \
         li { counter-increment: section; } \
         li::after { content: counters(section, \".\") \" \"; }",
    )];
    let tree = StyleTree::compute(&document, &sheets);

    // `::before` is generated before the child increments the counter, while
    // `::after` is generated afterward.
    assert_eq!(
        tree.pseudo(container, PseudoElement::Before)
            .expect("div ::before")
            .content
            .as_deref(),
        Some("0")
    );
    assert_eq!(
        tree.pseudo(container, PseudoElement::After)
            .expect("div ::after")
            .content
            .as_deref(),
        Some("1")
    );
    assert_eq!(
        tree.pseudo(outer_item, PseudoElement::After)
            .expect("outer li ::after")
            .content
            .as_deref(),
        Some("1 ")
    );
    assert_eq!(
        tree.pseudo(inner_item, PseudoElement::After)
            .expect("inner li ::after")
            .content
            .as_deref(),
        Some("1.1 ")
    );
}

#[test]
fn formats_counter_styles() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);

    let sheets = [StyleSheet::parse(
        "body { counter-reset: alpha latin roman hidden 3; } \
         p { counter-increment: alpha 27 latin 4 roman 9 hidden; } \
         p::before { content: counter(alpha, lower-alpha) \"/\" \
                              counter(latin, upper-alpha) \"/\" \
                              counter(roman, lower-roman) \"/\" \
                              counter(hidden, none); }",
    )];
    let tree = StyleTree::compute(&document, &sheets);
    let before = tree
        .pseudo(paragraph, PseudoElement::Before)
        .expect("::before style");
    assert_eq!(before.content.as_deref(), Some("aa/D/ix/"));
}

#[test]
fn parses_image_content_without_generating_text() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);

    let sheets = [StyleSheet::parse("p::after { content: url(hero.png); }")];
    let tree = StyleTree::compute(&document, &sheets);
    let after = tree
        .pseudo(paragraph, PseudoElement::After)
        .expect("::after style");
    assert_eq!(after.content, None);
    assert_eq!(after.content_image.as_deref(), Some("hero.png"));
}

#[test]
fn parses_opacity_and_visibility() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let hidden = element(&mut document, body, "div", &[("id", "hidden")]);
    let faded = element(&mut document, body, "div", &[("id", "faded")]);

    let sheets = [StyleSheet::parse(
        "#hidden { visibility: hidden; } #faded { opacity: 0.5; }",
    )];
    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(
        tree.get(hidden).expect("hidden style").visibility,
        nav_css::Visibility::Hidden
    );
    assert!((tree.get(faded).expect("faded style").opacity - 0.5).abs() < 0.001);
}

#[test]
fn parses_z_index_values() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let plain = element(&mut document, body, "div", &[("id", "plain")]);
    let raised = element(&mut document, body, "div", &[("id", "raised")]);
    let sunk = element(&mut document, body, "div", &[("id", "sunk")]);
    let reset = element(&mut document, body, "div", &[("id", "reset")]);

    let sheets = [StyleSheet::parse(
        "#raised { z-index: 42; } #sunk { z-index: -3; } \
         #reset { z-index: 7; z-index: auto; }",
    )];
    let tree = StyleTree::compute(&document, &sheets);

    assert_eq!(tree.get(plain).expect("plain style").z_index, None);
    assert_eq!(tree.get(raised).expect("raised style").z_index, Some(42));
    assert_eq!(tree.get(sunk).expect("sunk style").z_index, Some(-3));
    assert_eq!(tree.get(reset).expect("reset style").z_index, None);
}

#[test]
fn parses_object_fit_position_and_aspect_ratio() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let fitted = element(&mut document, body, "img", &[("id", "fitted")]);
    let bare = element(&mut document, body, "div", &[("id", "bare")]);
    let automatic = element(&mut document, body, "div", &[("id", "automatic")]);

    let sheets = [StyleSheet::parse(
        "#fitted { object-fit: cover; object-position: right bottom; aspect-ratio: 16 / 9; } \
         #bare { aspect-ratio: 1.5; } \
         #automatic { aspect-ratio: auto; }",
    )];
    let tree = StyleTree::compute(&document, &sheets);

    let fitted = tree.get(fitted).expect("fitted style");
    assert_eq!(fitted.object_fit, nav_css::ObjectFit::Cover);
    assert_eq!(
        fitted.object_position,
        nav_css::BackgroundPosition {
            x: Dimension::Percent(100.0),
            y: Dimension::Percent(100.0),
        }
    );
    assert_eq!(fitted.aspect_ratio, Some((16.0, 9.0)));
    assert_eq!(
        tree.get(bare).expect("bare style").aspect_ratio,
        Some((1.5, 1.0))
    );
    assert_eq!(
        tree.get(automatic).expect("automatic style").aspect_ratio,
        None
    );
    // object-position defaults to center, unlike background-position.
    assert_eq!(
        tree.get(automatic)
            .expect("automatic style")
            .object_position,
        nav_css::BackgroundPosition {
            x: Dimension::Percent(50.0),
            y: Dimension::Percent(50.0),
        }
    );
}

#[test]
fn applies_table_display_defaults() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let table = element(&mut document, body, "table", &[]);
    let head = element(&mut document, table, "thead", &[]);
    let body_group = element(&mut document, table, "tbody", &[]);
    let row = element(&mut document, body_group, "tr", &[]);
    let cell = element(&mut document, row, "td", &[]);
    let header_cell = element(&mut document, row, "th", &[]);

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, table).display, Display::Table);
    assert_eq!(style(&tree, head).display, Display::TableHeaderGroup);
    assert_eq!(style(&tree, body_group).display, Display::TableRowGroup);
    assert_eq!(style(&tree, row).display, Display::TableRow);
    assert_eq!(style(&tree, cell).display, Display::TableCell);
    assert_eq!(style(&tree, header_cell).display, Display::TableCell);
}

#[test]
fn parses_box_shadows_and_dashed_borders() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let shadowed = element(&mut document, body, "div", &[("id", "shadowed")]);
    let plain = element(&mut document, body, "div", &[("id", "plain")]);
    let dashed = element(&mut document, body, "div", &[("id", "dashed")]);

    let sheets = [StyleSheet::parse(
        "#shadowed { box-shadow: 2px 3px 4px 5px #112233, inset -1px 0 6px rgb(0 0 0 / 50%); } \
         #plain { box-shadow: none; } \
         #dashed { border: 4px dashed #ff0000; border-bottom-style: dotted; }",
    )];
    let tree = StyleTree::compute(&document, &sheets);

    let shadows = &tree.get(shadowed).expect("shadowed style").box_shadow;
    assert_eq!(shadows.len(), 2);
    assert_eq!(
        shadows[0],
        nav_css::BoxShadow {
            offset_x: 2.0,
            offset_y: 3.0,
            blur: 4.0,
            spread: 5.0,
            color: Some(Color::rgb(0x11, 0x22, 0x33)),
            inset: false,
        }
    );
    assert_eq!(shadows[1].offset_x, -1.0);
    assert_eq!(shadows[1].offset_y, 0.0);
    assert_eq!(shadows[1].blur, 6.0);
    assert_eq!(shadows[1].spread, 0.0);
    assert_eq!(
        shadows[1].color,
        Some(Color {
            red: 0,
            green: 0,
            blue: 0,
            alpha: 128,
        })
    );
    assert!(shadows[1].inset);

    assert!(tree.get(plain).expect("plain style").box_shadow.is_empty());

    let dashed_style = tree.get(dashed).expect("dashed style");
    assert_eq!(dashed_style.border_style.top, BorderStyle::Dashed);
    assert_eq!(dashed_style.border_style.bottom, BorderStyle::Dotted);
    // Dashed/dotted borders occupy their width in layout, like solid ones.
    assert_eq!(dashed_style.border_edges().top, 4.0);
    assert_eq!(dashed_style.border_edges().bottom, 4.0);
}
#[test]
fn parses_text_decoration_line() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let underline = element(
        &mut document,
        body,
        "div",
        &[("style", "text-decoration-line:underline")],
    );
    let none = element(
        &mut document,
        body,
        "div",
        &[("style", "text-decoration-line:none")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert!(style(&tree, underline).text_decoration.underline);
    assert!(!style(&tree, underline).text_decoration.line_through);
    assert!(!style(&tree, none).text_decoration.any());
}
#[test]
fn supports_rule_applies_supported_declarations_and_skips_unsupported() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let supported = element(&mut document, body, "div", &[("id", "a")]);
    let unsupported = element(&mut document, body, "div", &[("id", "b")]);

    let css = r#"
        @supports (display: grid) { #a { color: rgb(1, 2, 3); } }
        @supports (display: madeup) { #b { color: rgb(4, 5, 6); } }
    "#;
    let sheet = StyleSheet::parse(css);
    let tree = StyleTree::compute(&document, &[sheet]);

    assert_eq!(style(&tree, supported).color, Color::rgb(1, 2, 3));
    assert_eq!(style(&tree, unsupported).color, Color::BLACK);
}
#[test]
fn parses_intrinsic_width_keywords() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let min = element(
        &mut document,
        body,
        "div",
        &[("style", "width:min-content")],
    );
    let max = element(
        &mut document,
        body,
        "div",
        &[("style", "width:max-content")],
    );
    let maxw = element(
        &mut document,
        body,
        "div",
        &[("style", "max-width:max-content")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, min).width, Dimension::MinContent);
    assert_eq!(style(&tree, max).width, Dimension::MaxContent);
    assert_eq!(style(&tree, maxw).max_width, Dimension::MaxContent);
}
#[test]
fn parses_fit_content_width_as_intrinsic() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", &[]);
    let a = element(
        &mut document,
        body,
        "div",
        &[("style", "width:fit-content")],
    );
    let b = element(
        &mut document,
        body,
        "div",
        &[("style", "width:fit-content(200px)")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, a).width, Dimension::MaxContent);
    assert_eq!(style(&tree, b).width, Dimension::MaxContent);
}
#[test]
fn parses_font_face_rules() {
    let sheet = StyleSheet::parse(
        "@font-face { font-family: 'MyFont'; src: url('a.woff2') format('woff2'), url('a.woff'); font-weight: 700; font-style: italic; }",
    );
    let faces = sheet.font_faces();
    assert_eq!(faces.len(), 1);
    assert_eq!(faces[0].family, "MyFont");
    assert_eq!(
        faces[0].sources,
        vec!["a.woff2".to_owned(), "a.woff".to_owned()]
    );
    assert_eq!(faces[0].weight, Some(700));
    assert!(faces[0].italic);
}

#[test]
fn parses_google_fonts_faces_with_unknown_descriptors() {
    let sheet = StyleSheet::parse(
        "@font-face { font-family: 'Quicksand'; font-style: normal; font-weight: 400; \
         font-display: swap; font-stretch: normal; \
         src: url(https://fonts.gstatic.com/s/quicksand/v37/font.ttf) format('truetype'); }",
    );
    let faces = sheet.font_faces();
    assert_eq!(faces.len(), 1);
    assert_eq!(faces[0].family, "Quicksand");
    assert_eq!(
        faces[0].sources,
        vec!["https://fonts.gstatic.com/s/quicksand/v37/font.ttf".to_owned()]
    );
    assert_eq!(faces[0].weight, Some(400));
    assert!(!faces[0].italic);
}

#[test]
fn font_family_keeps_every_candidate_before_the_generic_fallback() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let stack = element(
        &mut document,
        body,
        "p",
        &[(
            "style",
            "font-family: \"Caviar Dreams\", \"Quicksand\", ui-rounded, serif",
        )],
    );
    let single = element(
        &mut document,
        body,
        "p",
        &[("style", "font-family: 'NavCustom'")],
    );
    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(
        style(&tree, stack).font_family,
        FontFamily::Stack(
            vec![
                "Caviar Dreams".into(),
                "Quicksand".into(),
                "ui-rounded".into()
            ]
            .into(),
            GenericFontFamily::Serif,
        )
    );
    let candidates: Vec<&str> = style(&tree, stack)
        .font_family
        .named_families()
        .iter()
        .map(|name| name.as_ref())
        .collect();
    assert_eq!(candidates, ["Caviar Dreams", "Quicksand", "ui-rounded"]);
    assert_eq!(
        style(&tree, single).font_family,
        FontFamily::Named("NavCustom".into())
    );
}

#[test]
fn html_width_height_attributes_are_presentational_hints() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let img = element(
        &mut document,
        body,
        "img",
        &[("src", "x.png"), ("width", "280"), ("height", "216")],
    );

    let tree = StyleTree::compute(&document, &[]);

    assert_eq!(style(&tree, img).width, Dimension::Px(280.0));
    assert_eq!(style(&tree, img).height, Dimension::Px(216.0));
}

#[test]
fn author_css_overrides_presentational_width_height_attributes() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let img = element(
        &mut document,
        body,
        "img",
        &[("src", "x.png"), ("width", "280"), ("height", "216")],
    );
    let sheet = StyleSheet::parse("img { width: 100px; height: auto; }");

    let tree = StyleTree::compute(&document, &[sheet]);

    assert_eq!(style(&tree, img).width, Dimension::Px(100.0));
    assert_eq!(style(&tree, img).height, Dimension::Auto);
}

#[test]
fn border_collapse_property_parses() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let table = element(
        &mut document,
        body,
        "table",
        &[("style", "border-collapse: collapse")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let s = style(&styles, table);
    assert_eq!(s.border_collapse, nav_css::BorderCollapse::Collapse);
}
