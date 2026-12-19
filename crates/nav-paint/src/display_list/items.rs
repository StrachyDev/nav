// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::sync::Arc;

use nav_css::{Color, TextDecoration};
use nav_layout::{LayoutBox, LayoutTree, Rect};
use nav_text::{FontFace, TextEngine};

/// A display item to paint.
#[derive(Clone, Debug, PartialEq)]
pub enum DisplayItem {
    /// Fill a rectangle with a solid color.
    FillRect {
        rect: Rect,
        color: Color,
        radius: nav_css::BorderRadius,
        clip: Option<Rect>,
    },
    /// Fill a rectangle with a linear gradient, painted over the background
    /// color.
    LinearGradient {
        rect: Rect,
        gradient: nav_css::LinearGradient,
        radius: nav_css::BorderRadius,
        clip: Option<Rect>,
    },
    /// Draw text at a position.
    Text {
        x: f32,
        y: f32,
        text: String,
        color: Color,
        font_size: f32,
        line_height: f32,
        letter_spacing: f32,
        face: FontFace,
        family: nav_text::FontFamily,
        /// Named `font-family` candidates, in order, used to select a loaded
        /// `@font-face`.
        family_names: Box<[Box<str>]>,
        clip: Option<Rect>,
    },
    /// Draw a decoded image scaled into a rectangle.
    Image {
        rect: Rect,
        /// Region of the source image (in source pixels) shown in `rect`;
        /// the full image unless `object-fit` crops it. Not scaled by
        /// [`DisplayList::scaled`], which only magnifies the destination.
        src_rect: Rect,
        image: nav_layout::ImageData,
        radius: nav_css::BorderRadius,
        clip: Option<Rect>,
    },
    /// Draw a `box-shadow` layer for the border box `rect`.
    BoxShadow {
        rect: Rect,
        offset_x: f32,
        offset_y: f32,
        blur: f32,
        spread: f32,
        color: Color,
        inset: bool,
        radius: nav_css::BorderRadius,
        clip: Option<Rect>,
    },
    /// Draw a rounded outline ring inside `rect`, with the given stroke width.
    Outline {
        rect: Rect,
        radius: nav_css::BorderRadius,
        width: f32,
        color: Color,
        clip: Option<Rect>,
    },
}

/// A list of display items in paint order.
#[derive(Clone, Debug)]
pub struct DisplayList {
    items: Vec<DisplayItem>,
    text: Arc<TextEngine>,
}

impl Default for DisplayList {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            text: Arc::new(TextEngine::bitmap()),
        }
    }
}

impl PartialEq for DisplayList {
    fn eq(&self, other: &Self) -> bool {
        self.items == other.items
    }
}

impl DisplayList {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an empty list that paints with `text`.
    pub fn with_text_engine(text: Arc<TextEngine>) -> Self {
        Self {
            items: Vec::new(),
            text,
        }
    }

    pub fn push(&mut self, item: DisplayItem) {
        self.items.push(item);
    }

    pub fn items(&self) -> &[DisplayItem] {
        &self.items
    }

    /// Returns the text engine used by this list.
    pub fn text_engine(&self) -> &TextEngine {
        &self.text
    }

    /// Returns a copy of the list magnified by `factor`, for page zoom and
    /// high-DPI screens.
    ///
    /// Geometry, clips, radii, stroke widths and text metrics are all
    /// multiplied, and glyphs are rasterized again at the larger size, so
    /// text stays sharp instead of being stretched as a bitmap would be.
    pub fn scaled(&self, factor: f32) -> DisplayList {
        let scale_rect = |rect: Rect| Rect {
            x: rect.x * factor,
            y: rect.y * factor,
            width: rect.width * factor,
            height: rect.height * factor,
        };
        let scale_clip = |clip: Option<Rect>| clip.map(scale_rect);
        let scale_radius = |radius: nav_css::BorderRadius| nav_css::BorderRadius {
            top_left: radius.top_left * factor,
            top_right: radius.top_right * factor,
            bottom_right: radius.bottom_right * factor,
            bottom_left: radius.bottom_left * factor,
        };
        let items = self
            .items
            .iter()
            .map(|item| match item {
                DisplayItem::FillRect {
                    rect,
                    color,
                    radius,
                    clip,
                } => DisplayItem::FillRect {
                    rect: scale_rect(*rect),
                    color: *color,
                    radius: scale_radius(*radius),
                    clip: scale_clip(*clip),
                },
                DisplayItem::LinearGradient {
                    rect,
                    gradient,
                    radius,
                    clip,
                } => DisplayItem::LinearGradient {
                    rect: scale_rect(*rect),
                    gradient: gradient.clone(),
                    radius: scale_radius(*radius),
                    clip: scale_clip(*clip),
                },
                DisplayItem::Text {
                    x,
                    y,
                    text,
                    color,
                    font_size,
                    line_height,
                    letter_spacing,
                    face,
                    family,
                    family_names,
                    clip,
                } => DisplayItem::Text {
                    x: x * factor,
                    y: y * factor,
                    text: text.clone(),
                    color: *color,
                    font_size: font_size * factor,
                    line_height: line_height * factor,
                    letter_spacing: letter_spacing * factor,
                    face: *face,
                    family: *family,
                    family_names: family_names.clone(),
                    clip: scale_clip(*clip),
                },
                DisplayItem::Image {
                    rect,
                    src_rect,
                    image,
                    radius,
                    clip,
                } => DisplayItem::Image {
                    rect: scale_rect(*rect),
                    // Source pixels do not change when the destination is magnified.
                    src_rect: *src_rect,
                    image: image.clone(),
                    radius: scale_radius(*radius),
                    clip: scale_clip(*clip),
                },
                DisplayItem::BoxShadow {
                    rect,
                    offset_x,
                    offset_y,
                    blur,
                    spread,
                    color,
                    inset,
                    radius,
                    clip,
                } => DisplayItem::BoxShadow {
                    rect: scale_rect(*rect),
                    offset_x: offset_x * factor,
                    offset_y: offset_y * factor,
                    blur: blur * factor,
                    spread: spread * factor,
                    color: *color,
                    inset: *inset,
                    radius: scale_radius(*radius),
                    clip: scale_clip(*clip),
                },
                DisplayItem::Outline {
                    rect,
                    radius,
                    width,
                    color,
                    clip,
                } => DisplayItem::Outline {
                    rect: scale_rect(*rect),
                    radius: scale_radius(*radius),
                    width: width * factor,
                    color: *color,
                    clip: scale_clip(*clip),
                },
            })
            .collect();
        DisplayList {
            items,
            text: Arc::clone(&self.text),
        }
    }
}
