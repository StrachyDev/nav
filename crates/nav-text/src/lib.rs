// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Text measurement and rasterization shared by layout and paint.
//!
//! The engine is the single source of truth for glyph advances, line metrics
//! and glyph coverage. Layout measures with it and paint rasterizes with the
//! same instance, so line breaking and glyph placement cannot drift apart.
//!
//! Two backends are provided:
//!
//! - [`TextEngine::embedded`] uses the bundled DejaVu Sans font;
//! - [`TextEngine::bitmap`] reproduces the historical 5x7 bitmap metrics and
//!   keeps tests deterministic.

mod bitmap;

use std::error::Error;
use std::fmt;
use std::sync::{Arc, OnceLock};

use fontdue::{Font, FontSettings};

/// The bundled font used by [`TextEngine::embedded`].
const EMBEDDED_FONT: &[u8] = include_bytes!("../assets/DejaVuSans.ttf");

/// Parsing the embedded font is expensive, so all engines share one instance.
static EMBEDDED_FONT_CACHE: OnceLock<Arc<Font>> = OnceLock::new();

/// The style attributes that influence text measurement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    /// Font size in CSS pixels.
    pub font_size: f32,
    /// Used line box height in pixels. `0.0` means the font's natural height.
    pub line_height: f32,
    /// Extra advance added after each character, in pixels.
    pub letter_spacing: f32,
}

impl TextStyle {
    /// Creates a style with the font's natural line height.
    pub fn new(font_size: f32) -> Self {
        Self {
            font_size,
            line_height: 0.0,
            letter_spacing: 0.0,
        }
    }

    /// Sets the used line box height.
    pub fn with_line_height(mut self, line_height: f32) -> Self {
        self.line_height = line_height;
        self
    }

    /// Sets the extra spacing added after each character.
    pub fn with_letter_spacing(mut self, letter_spacing: f32) -> Self {
        self.letter_spacing = letter_spacing;
        self
    }

    /// The line box height, falling back to the font's natural height.
    pub fn used_line_height(&self, metrics: LineMetrics) -> f32 {
        if self.line_height > 0.0 {
            self.line_height
        } else {
            metrics.height()
        }
    }
}

/// Vertical metrics of a font at a given size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineMetrics {
    /// Distance from the baseline to the top of the line, positive upward.
    pub ascent: f32,
    /// Distance from the baseline to the bottom of the line, positive downward
    /// (stored as a positive value).
    pub descent: f32,
    /// Recommended gap between consecutive lines.
    pub line_gap: f32,
}

impl LineMetrics {
    /// The natural line height, including the font's line gap.
    pub fn height(self) -> f32 {
        (self.ascent + self.descent + self.line_gap).max(0.0)
    }
}

/// A rasterized glyph mask.
///
/// `left` is the horizontal offset from the pen position and `top` is the
/// distance from the baseline to the top of the mask. Both are in pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlyphBitmap {
    pub width: usize,
    pub height: usize,
    pub left: i32,
    pub top: i32,
    /// Row-major 8-bit coverage values.
    pub coverage: Vec<u8>,
}

/// An error raised while loading a font.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontError(String);

impl FontError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for FontError {}

/// Measures and rasterizes text.
#[derive(Clone)]
pub struct TextEngine {
    backend: Backend,
}

#[derive(Clone)]
enum Backend {
    Bitmap,
    TrueType(Arc<Font>),
}

impl TextEngine {
    /// Creates the historical 5x7 bitmap backend.
    pub fn bitmap() -> Self {
        Self {
            backend: Backend::Bitmap,
        }
    }

    /// Creates an engine backed by the bundled DejaVu Sans font.
    ///
    /// The parsed font is cached, so creating additional engines is cheap.
    pub fn embedded() -> Self {
        let font = EMBEDDED_FONT_CACHE.get_or_init(|| {
            let font = Font::from_bytes(EMBEDDED_FONT, FontSettings::default())
                .expect("the bundled DejaVu Sans font must be valid");
            Arc::new(font)
        });
        Self {
            backend: Backend::TrueType(Arc::clone(font)),
        }
    }

    /// Creates an engine backed by a TrueType/OpenType font.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, FontError> {
        let font = Font::from_bytes(bytes, FontSettings::default()).map_err(FontError::new)?;
        Ok(Self {
            backend: Backend::TrueType(Arc::new(font)),
        })
    }

    /// Returns `true` when this engine uses the bitmap backend.
    pub fn is_bitmap(&self) -> bool {
        matches!(self.backend, Backend::Bitmap)
    }

    /// Returns the advance width of one character.
    pub fn advance(&self, ch: char, style: TextStyle) -> f32 {
        if style.font_size <= 0.0 {
            return 0.0;
        }
        let base = match &self.backend {
            Backend::Bitmap => style.font_size * 0.6,
            Backend::TrueType(font) => font.metrics(ch, style.font_size).advance_width.max(0.0),
        };
        (base + style.letter_spacing).max(0.0)
    }

    /// Returns the total advance width of `text`, including kerning when the
    /// backend supports it. Newlines do not contribute to the width.
    pub fn text_width(&self, text: &str, style: TextStyle) -> f32 {
        if style.font_size <= 0.0 {
            return 0.0;
        }
        match &self.backend {
            Backend::Bitmap => {
                let count = text.chars().filter(|ch| *ch != '\n').count();
                count as f32 * (style.font_size * 0.6 + style.letter_spacing).max(0.0)
            }
            Backend::TrueType(font) => {
                let mut width = 0.0;
                let mut previous = None;
                for ch in text.chars() {
                    if ch == '\n' {
                        previous = None;
                        continue;
                    }
                    let advance = (font.metrics(ch, style.font_size).advance_width.max(0.0)
                        + style.letter_spacing)
                        .max(0.0);
                    if let Some(left) = previous {
                        width += font
                            .horizontal_kern(left, ch, style.font_size)
                            .unwrap_or(0.0);
                    }
                    width += advance;
                    previous = Some(ch);
                }
                width
            }
        }
    }

    /// Returns the font's vertical metrics at `style.font_size`.
    pub fn line_metrics(&self, style: TextStyle) -> LineMetrics {
        if style.font_size <= 0.0 {
            return LineMetrics {
                ascent: 0.0,
                descent: 0.0,
                line_gap: 0.0,
            };
        }
        match &self.backend {
            Backend::Bitmap => LineMetrics {
                ascent: style.font_size,
                descent: 0.0,
                line_gap: 0.0,
            },
            Backend::TrueType(font) => font
                .horizontal_line_metrics(style.font_size)
                .map(|metrics| LineMetrics {
                    ascent: metrics.ascent.max(0.0),
                    descent: (-metrics.descent).max(0.0),
                    line_gap: metrics.line_gap.max(0.0),
                })
                .unwrap_or(LineMetrics {
                    ascent: style.font_size * 0.8,
                    descent: style.font_size * 0.2,
                    line_gap: 0.0,
                }),
        }
    }

    /// Rasterizes one character into an 8-bit coverage mask.
    ///
    /// Whitespace and zero-sized requests return `None`.
    pub fn rasterize(&self, ch: char, style: TextStyle) -> Option<GlyphBitmap> {
        if style.font_size <= 0.0 || ch.is_whitespace() {
            return None;
        }
        match &self.backend {
            Backend::Bitmap => rasterize_bitmap(ch, style.font_size),
            Backend::TrueType(font) => {
                let (metrics, coverage) = font.rasterize(ch, style.font_size);
                if metrics.width == 0 || metrics.height == 0 {
                    return None;
                }
                Some(GlyphBitmap {
                    width: metrics.width,
                    height: metrics.height,
                    left: metrics.xmin,
                    top: metrics.ymin + metrics.height as i32,
                    coverage,
                })
            }
        }
    }
}

impl fmt::Debug for TextEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let backend = match self.backend {
            Backend::Bitmap => "Bitmap",
            Backend::TrueType(_) => "TrueType",
        };
        f.debug_struct("TextEngine")
            .field("backend", &backend)
            .finish()
    }
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::embedded()
    }
}

fn rasterize_bitmap(ch: char, font_size: f32) -> Option<GlyphBitmap> {
    let glyph = bitmap::glyph(ch);
    let width = (font_size * 0.5).round().max(1.0) as usize;
    let height = font_size.round().max(1.0) as usize;
    let mut coverage = vec![0; width * height];
    for y in 0..height {
        let row = y * bitmap::GLYPH_HEIGHT as usize / height;
        for x in 0..width {
            let col = x * bitmap::GLYPH_WIDTH as usize / width;
            if (glyph[col] >> row) & 1 != 0 {
                coverage[y * width + x] = 255;
            }
        }
    }
    if coverage.iter().all(|value| *value == 0) {
        return None;
    }
    Some(GlyphBitmap {
        width,
        height,
        left: 0,
        top: height as i32,
        coverage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitmap_keeps_historical_metrics() {
        let engine = TextEngine::bitmap();
        let style = TextStyle::new(16.0);
        assert_eq!(engine.advance('x', style), 9.6);
        assert!((engine.text_width("hello", style) - 48.0).abs() < 0.001);
        assert_eq!(engine.line_metrics(style).ascent, 16.0);
    }

    #[test]
    fn bitmap_rasterizes_printable_ascii() {
        let engine = TextEngine::bitmap();
        let glyph = engine
            .rasterize('H', TextStyle::new(14.0))
            .expect("bitmap glyph");
        assert_eq!(glyph.width, 7);
        assert_eq!(glyph.height, 14);
        assert!(glyph.coverage.iter().any(|value| *value != 0));
        assert!(engine.rasterize(' ', TextStyle::new(14.0)).is_none());
    }

    #[test]
    fn letter_spacing_adds_to_advances_and_width() {
        let engine = TextEngine::bitmap();
        let base = TextStyle::new(16.0);
        let spaced = base.with_letter_spacing(2.0);
        assert_eq!(engine.advance('x', spaced), engine.advance('x', base) + 2.0);
        assert_eq!(
            engine.text_width("hello", spaced),
            engine.text_width("hello", base) + 10.0
        );
    }

    #[test]
    fn embedded_font_has_proportional_advances() {
        let engine = TextEngine::embedded();
        let style = TextStyle::new(16.0);
        assert!(!engine.is_bitmap());
        assert!(engine.advance('W', style) > engine.advance('i', style));
        let glyph = engine.rasterize('A', style).expect("truetype glyph");
        assert!(glyph.width > 0 && glyph.height > 0);
        assert!(glyph.coverage.iter().any(|value| *value != 0));
        assert!(engine.line_metrics(style).height() > 0.0);
    }

    #[test]
    fn rejects_invalid_font_bytes() {
        assert!(TextEngine::from_bytes(vec![0, 1, 2, 3]).is_err());
    }
}
