// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The browser chrome: toolbar geometry, painting and hit testing.
//!
//! Rectangles and text go through the engine's own display list and
//! rasterizer. Icons are anti-aliased strokes drawn straight into the
//! window buffer, because the embedded font has no arrow glyphs.

use std::sync::Arc;

use nav_engine::{
    BorderRadius, Canvas, Color, DisplayItem, DisplayList, FontFace, Rect, TextEngine, TextStyle,
    render_to_canvas,
};

use crate::address_bar::AddressBar;
use crate::frame::{Frame, Stroke};

/// Toolbar dimensions in logical pixels, multiplied by the window scale.
const HEIGHT: f32 = 44.0;
const BUTTON: f32 = 32.0;
const MARGIN: f32 = 6.0;
const GAP: f32 = 2.0;
const FIELD_HEIGHT: f32 = 32.0;
const FIELD_PADDING: f32 = 14.0;
const FONT_SIZE: f32 = 14.0;
const PROGRESS_HEIGHT: f32 = 2.0;

const BACKGROUND: Color = Color::rgb(0xff, 0xff, 0xff);
const SEPARATOR: Color = Color::rgb(0xda, 0xdc, 0xe0);
const FIELD: Color = Color::rgb(0xf1, 0xf3, 0xf4);
const FIELD_HOVER: Color = Color::rgb(0xe8, 0xea, 0xed);
const BUTTON_HOVER: Color = Color::rgb(0xe8, 0xea, 0xed);
const BUTTON_PRESSED: Color = Color::rgb(0xda, 0xdc, 0xe0);
const TEXT: Color = Color::rgb(0x20, 0x21, 0x24);
const PLACEHOLDER: Color = Color::rgb(0x80, 0x86, 0x8b);
const SELECTION: Color = Color::rgb(0xc2, 0xdb, 0xff);
const ACCENT: Color = Color::rgb(0x1a, 0x73, 0xe8);
const ICON: Color = Color::rgb(0x5f, 0x63, 0x68);
const ICON_DISABLED: Color = Color::rgb(0xbd, 0xc1, 0xc6);

/// A toolbar element under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromeTarget {
    Back,
    Forward,
    Reload,
    Address,
}

/// What the toolbar shows.
pub struct ChromeState<'a> {
    pub address: &'a AddressBar,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub loading: bool,
    /// Position of the indeterminate progress bar, from 0 to 1.
    pub progress: f32,
    pub hover: Option<ChromeTarget>,
    pub pressed: Option<ChromeTarget>,
}

/// Toolbar geometry for one window size, in device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChromeLayout {
    pub scale: f32,
    pub width: u32,
    pub height: u32,
    pub back: Rect,
    pub forward: Rect,
    pub reload: Rect,
    pub field: Rect,
}

impl ChromeLayout {
    pub fn new(width: u32, scale: f32) -> Self {
        let scale = scale.max(0.5);
        let height = (HEIGHT * scale).round();
        let button = BUTTON * scale;
        let top = ((height - button) / 2.0).round();
        let mut x = MARGIN * scale;
        let mut next_button = || {
            let rect = Rect {
                x: x.round(),
                y: top,
                width: button.round(),
                height: button.round(),
            };
            x += button + GAP * scale;
            rect
        };
        let back = next_button();
        let forward = next_button();
        let reload = next_button();
        let field_x = (reload.x + reload.width + MARGIN * scale).round();
        let field_height = (FIELD_HEIGHT * scale).round();
        let field = Rect {
            x: field_x,
            y: ((height - field_height) / 2.0).round(),
            width: (width as f32 - field_x - MARGIN * 2.0 * scale)
                .max(0.0)
                .round(),
            height: field_height,
        };
        Self {
            scale,
            width,
            height: height as u32,
            back,
            forward,
            reload,
            field,
        }
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<ChromeTarget> {
        [
            (self.back, ChromeTarget::Back),
            (self.forward, ChromeTarget::Forward),
            (self.reload, ChromeTarget::Reload),
            (self.field, ChromeTarget::Address),
        ]
        .into_iter()
        .find(|(rect, _)| rect.contains(x, y))
        .map(|(_, target)| target)
    }

    fn text_style(&self) -> TextStyle {
        TextStyle::new(FONT_SIZE * self.scale).with_line_height(self.field.height)
    }

    fn text_left(&self) -> f32 {
        self.field.x + FIELD_PADDING * self.scale
    }

    fn text_width(&self) -> f32 {
        (self.field.width - 2.0 * FIELD_PADDING * self.scale).max(1.0)
    }
}

/// Paints the toolbar and remembers how far the address text is scrolled.
pub struct Chrome {
    text: Arc<TextEngine>,
    /// Horizontal scroll of the address text, so the caret stays visible.
    text_scroll: f32,
}

impl Chrome {
    pub fn new(text: Arc<TextEngine>) -> Self {
        Self {
            text,
            text_scroll: 0.0,
        }
    }

    /// Returns the x offset, relative to the start of the text, of the
    /// position before each byte offset in `text` that starts a character.
    /// The rasterizer advances glyph by glyph, so the caret uses the same
    /// sums instead of kerned widths.
    fn advances(&self, text: &str, style: TextStyle) -> Vec<(usize, f32)> {
        let mut x = 0.0;
        let mut positions = Vec::with_capacity(text.len() + 1);
        for (index, ch) in text.char_indices() {
            positions.push((index, x));
            x += self.text.advance(ch, style);
        }
        positions.push((text.len(), x));
        positions
    }

    fn offset_of(&self, text: &str, position: usize, style: TextStyle) -> f32 {
        self.advances(text, style)
            .into_iter()
            .find(|(index, _)| *index >= position)
            .map_or(0.0, |(_, x)| x)
    }

    /// Returns the byte offset in the address text closest to window `x`.
    pub fn caret_at(&self, layout: &ChromeLayout, address: &AddressBar, x: f32) -> usize {
        let local = x - layout.text_left() + self.text_scroll;
        self.advances(address.text(), layout.text_style())
            .windows(2)
            .find(|pair| local < (pair[0].1 + pair[1].1) / 2.0)
            .map_or(address.text().len(), |pair| pair[0].0)
    }

    /// Paints the toolbar background, buttons and address field.
    pub fn render(&mut self, layout: &ChromeLayout, state: &ChromeState<'_>) -> Canvas {
        let scale = layout.scale;
        let mut list = DisplayList::with_text_engine(Arc::clone(&self.text));
        let fill = |list: &mut DisplayList, rect: Rect, color: Color, radius: f32| {
            list.push(DisplayItem::FillRect {
                rect,
                color,
                radius: rounded(radius),
                clip: None,
            });
        };

        // Bottom separator.
        fill(
            &mut list,
            Rect {
                x: 0.0,
                y: layout.height as f32 - scale.round().max(1.0),
                width: layout.width as f32,
                height: scale.round().max(1.0),
            },
            SEPARATOR,
            0.0,
        );

        for (target, rect, enabled) in [
            (ChromeTarget::Back, layout.back, state.can_go_back),
            (ChromeTarget::Forward, layout.forward, state.can_go_forward),
            (ChromeTarget::Reload, layout.reload, true),
        ] {
            if !enabled {
                continue;
            }
            let color = if state.pressed == Some(target) && state.hover == Some(target) {
                Some(BUTTON_PRESSED)
            } else if state.hover == Some(target) {
                Some(BUTTON_HOVER)
            } else {
                None
            };
            if let Some(color) = color {
                fill(&mut list, rect, color, rect.height / 2.0);
            }
        }

        let field = layout.field;
        let radius = field.height / 2.0;
        let focused = state.address.is_focused();
        if focused {
            fill(&mut list, field, BACKGROUND, radius);
            list.push(DisplayItem::Outline {
                rect: field,
                radius: rounded(radius),
                width: (2.0 * scale).round().max(1.0),
                color: ACCENT,
                clip: None,
            });
        } else {
            let color = if state.hover == Some(ChromeTarget::Address) {
                FIELD_HOVER
            } else {
                FIELD
            };
            fill(&mut list, field, color, radius);
        }

        let style = layout.text_style();
        let text = state.address.text();
        let inner = layout.text_width();
        if focused {
            let caret = self.offset_of(text, state.address.caret(), style);
            if caret - self.text_scroll > inner {
                self.text_scroll = caret - inner;
            } else if caret < self.text_scroll {
                self.text_scroll = caret;
            }
            let total = self.offset_of(text, text.len(), style);
            self.text_scroll = self.text_scroll.min((total - inner).max(0.0)).max(0.0);
        } else {
            self.text_scroll = 0.0;
        }
        let text_clip = Rect {
            x: layout.text_left(),
            y: field.y,
            width: inner,
            height: field.height,
        };
        let origin = layout.text_left() - self.text_scroll;

        let selection = state.address.selection();
        if focused && !selection.is_empty() {
            let start = self.offset_of(text, selection.start, style);
            let end = self.offset_of(text, selection.end, style);
            let line = style.font_size * 1.4;
            list.push(DisplayItem::FillRect {
                rect: Rect {
                    x: origin + start,
                    y: field.y + (field.height - line) / 2.0,
                    width: end - start,
                    height: line,
                },
                color: SELECTION,
                radius: BorderRadius::default(),
                clip: Some(text_clip),
            });
        }

        let (shown, color) = if text.is_empty() && !focused {
            ("Rechercher ou saisir une adresse", PLACEHOLDER)
        } else {
            (text, TEXT)
        };
        list.push(DisplayItem::Text {
            x: origin,
            y: field.y,
            text: shown.to_owned(),
            color,
            font_size: style.font_size,
            line_height: field.height,
            letter_spacing: 0.0,
            face: FontFace::Regular,
            family: nav_engine::TextFontFamily::SansSerif,
            family_names: Box::new([]),
            clip: Some(text_clip),
        });

        if focused && selection.is_empty() {
            let caret = self.offset_of(text, state.address.caret(), style);
            let line = style.font_size * 1.3;
            list.push(DisplayItem::FillRect {
                rect: Rect {
                    x: (origin + caret).round(),
                    y: (field.y + (field.height - line) / 2.0).round(),
                    width: scale.round().max(1.0),
                    height: line.round(),
                },
                color: TEXT,
                radius: BorderRadius::default(),
                clip: None,
            });
        }

        if state.loading {
            let height = (PROGRESS_HEIGHT * scale).round().max(1.0);
            let segment = layout.width as f32 / 3.0;
            let x = state.progress * (layout.width as f32 + segment) - segment;
            list.push(DisplayItem::FillRect {
                rect: Rect {
                    x,
                    y: layout.height as f32 - height,
                    width: segment,
                    height,
                },
                color: ACCENT,
                radius: BorderRadius::default(),
                clip: None,
            });
        }

        render_to_canvas(&list, layout.width, layout.height, BACKGROUND)
    }

    /// Draws the button icons on top of the toolbar in `frame`.
    pub fn draw_icons(frame: &mut Frame<'_>, layout: &ChromeLayout, state: &ChromeState<'_>) {
        let scale = layout.scale;
        let width = 1.8 * scale;
        let color = |enabled: bool| if enabled { ICON } else { ICON_DISABLED };

        let arrow = |rect: Rect, direction: f32| -> Vec<Stroke> {
            let (cx, cy) = center(rect);
            let half = 6.5 * scale;
            let head = 5.0 * scale;
            let tip = cx - direction * half;
            vec![
                Stroke::new((cx + direction * half, cy), (tip, cy)),
                Stroke::new((tip, cy), (tip + direction * head, cy - head)),
                Stroke::new((tip, cy), (tip + direction * head, cy + head)),
            ]
        };
        frame.draw_strokes(&arrow(layout.back, 1.0), width, color(state.can_go_back));
        frame.draw_strokes(
            &arrow(layout.forward, -1.0),
            width,
            color(state.can_go_forward),
        );

        let (cx, cy) = center(layout.reload);
        if state.loading {
            let half = 5.5 * scale;
            frame.draw_strokes(
                &[
                    Stroke::new((cx - half, cy - half), (cx + half, cy + half)),
                    Stroke::new((cx - half, cy + half), (cx + half, cy - half)),
                ],
                width,
                ICON,
            );
        } else {
            // A clockwise circular arrow: an open arc from the top right,
            // ending in an arrowhead that points along the arc.
            let radius = 6.5 * scale;
            let start = -50f32.to_radians();
            let sweep = 280f32.to_radians();
            let steps = 28;
            let point = |angle: f32| (cx + radius * angle.cos(), cy + radius * angle.sin());
            let mut strokes: Vec<Stroke> = (0..steps)
                .map(|step| {
                    let a = start + sweep * step as f32 / steps as f32;
                    let b = start + sweep * (step + 1) as f32 / steps as f32;
                    Stroke::new(point(a), point(b))
                })
                .collect();
            // The arc starts at `start` and runs clockwise (increasing angle
            // in screen space), so the head sits at its start and points
            // backwards along the tangent, towards decreasing angles.
            let tip = point(start);
            let head = 4.0 * scale;
            let tangent = (start.sin(), -start.cos());
            let normal = (start.cos(), start.sin());
            let back = (tip.0 - tangent.0 * head, tip.1 - tangent.1 * head);
            strokes.push(Stroke::new(
                tip,
                (
                    back.0 + normal.0 * head * 0.9,
                    back.1 + normal.1 * head * 0.9,
                ),
            ));
            strokes.push(Stroke::new(
                tip,
                (
                    back.0 - normal.0 * head * 0.9,
                    back.1 - normal.1 * head * 0.9,
                ),
            ));
            frame.draw_strokes(&strokes, width, ICON);
        }
    }
}

/// The pieces of one window frame, already painted.
pub struct FrameParts<'a> {
    pub layout: &'a ChromeLayout,
    pub state: &'a ChromeState<'a>,
    pub chrome: &'a Canvas,
    pub page: Option<&'a Canvas>,
    pub status: Option<&'a Canvas>,
}

/// Composes a window frame into `pixels`: the page below the toolbar, the
/// toolbar and its icons, then the status bubble in the bottom-left corner.
/// The window and the snapshot tests both go through this function.
pub fn compose_frame(pixels: &mut [u32], width: u32, height: u32, parts: &FrameParts<'_>) {
    pixels.fill(0x00ff_ffff);
    let mut frame = Frame::new(pixels, width, height);
    if let Some(page) = parts.page {
        frame.blit(page, 0, parts.layout.height as i32);
    }
    frame.blit(parts.chrome, 0, 0);
    Chrome::draw_icons(&mut frame, parts.layout, parts.state);
    if let Some(status) = parts.status {
        frame.blit(status, 0, height as i32 - status.height() as i32);
    }
}

/// Paints the hovered link's URL in a small bubble, like browsers do in the
/// bottom-left corner.
pub fn render_status(text: &Arc<TextEngine>, message: &str, max_width: u32, scale: f32) -> Canvas {
    let style = TextStyle::new(12.0 * scale);
    let padding = (8.0 * scale).round();
    let height = (24.0 * scale).round();
    let available = (max_width as f32 - 2.0 * padding).max(0.0);

    let mut shown = message.to_owned();
    if text.text_width(&shown, style) > available {
        let ellipsis = text.text_width("…", style);
        let mut width = 0.0;
        shown = message
            .chars()
            .take_while(|ch| {
                width += text.advance(*ch, style);
                width + ellipsis <= available
            })
            .collect();
        shown.push('…');
    }
    let width = (text.text_width(&shown, style) + 2.0 * padding)
        .ceil()
        .min(max_width as f32);

    let mut list = DisplayList::with_text_engine(Arc::clone(text));
    let rect = Rect {
        x: 0.0,
        y: 0.0,
        width,
        height,
    };
    list.push(DisplayItem::FillRect {
        rect,
        color: SEPARATOR,
        radius: BorderRadius {
            top_right: 6.0 * scale,
            ..BorderRadius::default()
        },
        clip: None,
    });
    list.push(DisplayItem::FillRect {
        rect: Rect {
            x: 0.0,
            y: scale.round().max(1.0),
            width: width - scale.round().max(1.0),
            height: height - scale.round().max(1.0),
        },
        color: FIELD,
        radius: BorderRadius {
            top_right: 5.0 * scale,
            ..BorderRadius::default()
        },
        clip: None,
    });
    list.push(DisplayItem::Text {
        x: padding,
        y: 0.0,
        text: shown,
        color: TEXT,
        font_size: style.font_size,
        line_height: height,
        letter_spacing: 0.0,
        face: FontFace::Regular,
        family: nav_engine::TextFontFamily::SansSerif,
        family_names: Box::new([]),
        clip: None,
    });
    render_to_canvas(&list, width as u32, height as u32, Color::TRANSPARENT)
}

fn rounded(radius: f32) -> BorderRadius {
    BorderRadius {
        top_left: radius,
        top_right: radius,
        bottom_right: radius,
        bottom_left: radius,
    }
}

fn center(rect: Rect) -> (f32, f32) {
    (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_places_buttons_before_the_field() {
        let layout = ChromeLayout::new(800, 1.0);
        assert_eq!(layout.height, 44);
        assert!(layout.back.x < layout.forward.x);
        assert!(layout.forward.x < layout.reload.x);
        assert!(layout.reload.x + layout.reload.width <= layout.field.x);
        assert!(layout.field.x + layout.field.width < 800.0);
    }

    #[test]
    fn layout_scales_with_the_window() {
        let normal = ChromeLayout::new(1600, 1.0);
        let doubled = ChromeLayout::new(1600, 2.0);
        assert_eq!(doubled.height, normal.height * 2);
        assert_eq!(doubled.back.width, normal.back.width * 2.0);
    }

    #[test]
    fn hit_testing_finds_each_control() {
        let layout = ChromeLayout::new(800, 1.0);
        let (x, y) = center(layout.back);
        assert_eq!(layout.hit(x, y), Some(ChromeTarget::Back));
        let (x, y) = center(layout.reload);
        assert_eq!(layout.hit(x, y), Some(ChromeTarget::Reload));
        let (x, y) = center(layout.field);
        assert_eq!(layout.hit(x, y), Some(ChromeTarget::Address));
        assert_eq!(layout.hit(1.0, 1.0), None);
    }

    #[test]
    fn caret_positions_follow_glyph_advances() {
        let chrome = Chrome::new(Arc::new(TextEngine::bitmap()));
        let layout = ChromeLayout::new(800, 1.0);
        let mut address = AddressBar::default();
        address.set_text("abcd");
        let left = layout.text_left();
        // The bitmap backend advances 0.6 em = 8.4 px per character at 14 px.
        assert_eq!(chrome.caret_at(&layout, &address, left - 5.0), 0);
        assert_eq!(chrome.caret_at(&layout, &address, left + 9.0), 1);
        assert_eq!(chrome.caret_at(&layout, &address, left + 13.0), 2);
        assert_eq!(chrome.caret_at(&layout, &address, left + 500.0), 4);
    }

    #[test]
    fn status_bubble_truncates_long_urls() {
        let text = Arc::new(TextEngine::bitmap());
        let canvas = render_status(&text, &"x".repeat(500), 200, 1.0);
        assert!(canvas.width() <= 200);
        assert_eq!(canvas.height(), 24);
    }
}
