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
//! - [`TextEngine::embedded`] uses the bundled Noto Sans font;
//! - [`TextEngine::bitmap`] reproduces the historical 5x7 bitmap metrics and
//!   keeps tests deterministic.

mod bitmap;

use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};

use fontdue::{Font, FontSettings};

/// The bundled fonts used by [`TextEngine::embedded`].
const EMBEDDED_REGULAR: &[u8] = include_bytes!("../assets/NotoSans-Regular.ttf");
const EMBEDDED_BOLD: &[u8] = include_bytes!("../assets/NotoSans-Bold.ttf");
const EMBEDDED_ITALIC: &[u8] = include_bytes!("../assets/NotoSans-Italic.ttf");
const EMBEDDED_BOLD_ITALIC: &[u8] = include_bytes!("../assets/NotoSans-BoldItalic.ttf");
const EMBEDDED_MONO_REGULAR: &[u8] = include_bytes!("../assets/NotoSansMono-Regular.ttf");
const EMBEDDED_MONO_BOLD: &[u8] = include_bytes!("../assets/NotoSansMono-Bold.ttf");

/// Parsing the embedded fonts is expensive, so all engines share one set.
static EMBEDDED_FONT_CACHE: OnceLock<FontFamilies> = OnceLock::new();

/// The font face selected by weight and style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontFace {
    #[default]
    Regular,
    Bold,
    Italic,
    BoldItalic,
}

/// Generic font family.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontFamily {
    #[default]
    SansSerif,
    Serif,
    Monospace,
}

/// How many named families a `TextStyle` can try before its generic fallback.
const MAX_NAMED_FAMILIES: usize = 8;

fn family_hash(name: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in name.trim().as_bytes() {
        let b = if b.is_ascii_uppercase() { b + 32 } else { b };
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    if h == 0 { 1 } else { h }
}

/// The style attributes that influence text measurement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    /// Font size in CSS pixels.
    pub font_size: f32,
    /// Used line box height in pixels. `0.0` means the font's natural height.
    pub line_height: f32,
    /// Extra advance added after each character, in pixels.
    pub letter_spacing: f32,
    /// The face used to measure and rasterize glyphs.
    pub face: FontFace,
    /// The generic family used to measure and rasterize glyphs.
    pub family: FontFamily,
    /// Hashes of the CSS `font-family` candidates, tried in order.
    named_families: [u64; MAX_NAMED_FAMILIES],
    /// How many entries of `named_families` are in use.
    named_family_count: u8,
}

impl TextStyle {
    /// Creates a style with the font's natural line height.
    pub fn new(font_size: f32) -> Self {
        Self {
            font_size,
            line_height: 0.0,
            letter_spacing: 0.0,
            face: FontFace::Regular,
            family: FontFamily::SansSerif,
            named_families: [0; MAX_NAMED_FAMILIES],
            named_family_count: 0,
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

    /// Selects the face used for measurement and rasterization.
    pub fn with_face(mut self, face: FontFace) -> Self {
        self.face = face;
        self
    }

    /// Selects the generic family used for measurement and rasterization.
    pub fn with_family(mut self, family: FontFamily) -> Self {
        self.family = family;
        self
    }

    /// Selects one named CSS family. Matching is case-insensitive.
    pub fn with_family_name(mut self, name: Option<&str>) -> Self {
        self.named_families = [0; MAX_NAMED_FAMILIES];
        self.named_family_count = 0;
        if let Some(name) = name {
            self.named_families[0] = family_hash(name);
            self.named_family_count = 1;
        }
        self
    }

    /// Selects an ordered list of named CSS families. The first family the
    /// text engine actually has is used; otherwise the generic family applies.
    pub fn with_family_names(mut self, names: &[Box<str>]) -> Self {
        self.named_families = [0; MAX_NAMED_FAMILIES];
        self.named_family_count = 0;
        for name in names.iter().take(MAX_NAMED_FAMILIES) {
            self.named_families[self.named_family_count as usize] = family_hash(name);
            self.named_family_count += 1;
        }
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

/// A font face loaded from a `@font-face` rule.
#[derive(Clone, Debug)]
pub struct WebFont {
    pub family: String,
    pub face: FontFace,
    pub bytes: Vec<u8>,
}

impl WebFont {
    pub fn new(family: impl Into<String>, face: FontFace, bytes: Vec<u8>) -> Self {
        Self {
            family: family.into(),
            face,
            bytes,
        }
    }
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
    TrueType(FontFamilies),
}

/// The four faces of a family.
#[derive(Clone)]
struct FontSet {
    regular: Arc<Font>,
    bold: Arc<Font>,
    italic: Arc<Font>,
    bold_italic: Arc<Font>,
}

impl FontSet {
    fn font(&self, face: FontFace) -> &Font {
        match face {
            FontFace::Regular => &self.regular,
            FontFace::Bold => &self.bold,
            FontFace::Italic => &self.italic,
            FontFace::BoldItalic => &self.bold_italic,
        }
    }
}

#[derive(Clone)]
struct NamedFont {
    name_hash: u64,
    set: FontSet,
}

#[derive(Clone)]
struct FontFamilies {
    sans: FontSet,
    mono: FontSet,
    named: Vec<NamedFont>,
    glyph_cache: Arc<Mutex<HashMap<GlyphKey, Option<GlyphBitmap>>>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct GlyphKey {
    font: usize,
    ch: char,
    size_bits: u32,
}

impl FontFamilies {
    fn font(&self, style: TextStyle) -> &Font {
        for &hash in &style.named_families[..style.named_family_count as usize] {
            for named in &self.named {
                if named.name_hash == hash {
                    return named.set.font(style.face);
                }
            }
        }
        match style.family {
            FontFamily::SansSerif | FontFamily::Serif => self.sans.font(style.face),
            FontFamily::Monospace => self.mono.font(style.face),
        }
    }
}

impl TextEngine {
    /// Creates the historical 5x7 bitmap backend.
    pub fn bitmap() -> Self {
        Self {
            backend: Backend::Bitmap,
        }
    }

    /// Creates an engine backed by the bundled Noto Sans faces.
    ///
    /// The parsed fonts are cached, so creating additional engines is cheap.
    pub fn embedded() -> Self {
        let fonts = EMBEDDED_FONT_CACHE.get_or_init(|| FontFamilies {
            sans: FontSet {
                regular: parse_embedded(EMBEDDED_REGULAR, "NotoSans-Regular.ttf"),
                bold: parse_embedded(EMBEDDED_BOLD, "NotoSans-Bold.ttf"),
                italic: parse_embedded(EMBEDDED_ITALIC, "NotoSans-Italic.ttf"),
                bold_italic: parse_embedded(EMBEDDED_BOLD_ITALIC, "NotoSans-BoldItalic.ttf"),
            },
            mono: FontSet {
                regular: parse_embedded(EMBEDDED_MONO_REGULAR, "NotoSansMono-Regular.ttf"),
                bold: parse_embedded(EMBEDDED_MONO_BOLD, "NotoSansMono-Bold.ttf"),
                // No bundled mono italic variants; reuse upright faces.
                italic: parse_embedded(EMBEDDED_MONO_REGULAR, "NotoSansMono-Regular.ttf"),
                bold_italic: parse_embedded(EMBEDDED_MONO_BOLD, "NotoSansMono-Bold.ttf"),
            },
            named: Vec::new(),
            glyph_cache: Arc::new(Mutex::new(HashMap::new())),
        });
        Self {
            backend: Backend::TrueType(fonts.clone()),
        }
    }

    /// Creates an engine backed by a TrueType/OpenType font.
    ///
    /// The single face serves every weight and style request.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, FontError> {
        let font =
            Arc::new(Font::from_bytes(bytes, FontSettings::default()).map_err(FontError::new)?);
        let set = FontSet {
            regular: Arc::clone(&font),
            bold: Arc::clone(&font),
            italic: Arc::clone(&font),
            bold_italic: font,
        };
        Ok(Self {
            backend: Backend::TrueType(FontFamilies {
                sans: set.clone(),
                mono: set,
                named: Vec::new(),
                glyph_cache: Arc::new(Mutex::new(HashMap::new())),
            }),
        })
    }

    /// Returns a copy of this engine with additional named `@font-face` fonts.
    ///
    /// This keeps the embedded generic families as fallback. Named families are
    /// matched case-insensitively by family name and by requested face
    /// (weight/style); missing faces fall back to regular.
    pub fn with_web_fonts(&self, fonts: Vec<WebFont>) -> Self {
        let Backend::TrueType(mut families) = self.backend.clone() else {
            return self.clone();
        };
        for font in fonts {
            let name_hash = family_hash(&font.family);
            let parsed = match Font::from_bytes(font.bytes, FontSettings::default()) {
                Ok(f) => Arc::new(f),
                Err(_) => continue,
            };
            // Find or create named family entry.
            let idx = families.named.iter().position(|n| n.name_hash == name_hash);
            let entry = if let Some(i) = idx {
                &mut families.named[i]
            } else {
                // Start from sans as a reasonable default for missing faces.
                families.named.push(NamedFont {
                    name_hash,
                    set: families.sans.clone(),
                });
                families.named.last_mut().unwrap()
            };
            match font.face {
                FontFace::Regular => entry.set.regular = parsed,
                FontFace::Bold => entry.set.bold = parsed,
                FontFace::Italic => entry.set.italic = parsed,
                FontFace::BoldItalic => entry.set.bold_italic = parsed,
            }
        }
        Self {
            backend: Backend::TrueType(families),
        }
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
            Backend::TrueType(fonts) => fonts
                .font(style)
                .metrics(ch, style.font_size)
                .advance_width
                .max(0.0),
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
            Backend::TrueType(fonts) => {
                let font = fonts.font(style);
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
            Backend::TrueType(fonts) => {
                let font = fonts.font(style);
                font.horizontal_line_metrics(style.font_size)
                    .map(|metrics| LineMetrics {
                        ascent: metrics.ascent.max(0.0),
                        descent: (-metrics.descent).max(0.0),
                        line_gap: metrics.line_gap.max(0.0),
                    })
                    .unwrap_or(LineMetrics {
                        ascent: style.font_size * 0.8,
                        descent: style.font_size * 0.2,
                        line_gap: 0.0,
                    })
            }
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
            Backend::TrueType(fonts) => {
                let font = fonts.font(style);
                let key = GlyphKey {
                    font: font as *const Font as usize,
                    ch,
                    size_bits: style.font_size.to_bits(),
                };
                if let Some(cached) = fonts.glyph_cache.lock().unwrap().get(&key).cloned() {
                    return cached;
                }
                let (metrics, coverage) = font.rasterize(ch, style.font_size);
                let bitmap = if metrics.width == 0 || metrics.height == 0 {
                    None
                } else {
                    Some(GlyphBitmap {
                        width: metrics.width,
                        height: metrics.height,
                        left: metrics.xmin,
                        top: metrics.ymin + metrics.height as i32,
                        coverage,
                    })
                };
                let mut cache = fonts.glyph_cache.lock().unwrap();
                if cache.len() > 20_000 {
                    cache.clear();
                }
                cache.insert(key, bitmap.clone());
                bitmap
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

fn parse_embedded(bytes: &'static [u8], name: &str) -> Arc<Font> {
    let font = Font::from_bytes(bytes, FontSettings::default())
        .unwrap_or_else(|_| panic!("the bundled {name} font must be valid"));
    Arc::new(font)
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
    fn embedded_faces_change_advances_and_glyphs() {
        let engine = TextEngine::embedded();
        let regular = TextStyle::new(16.0);
        let bold = regular.with_face(FontFace::Bold);
        let italic = regular.with_face(FontFace::Italic);
        let bold_italic = regular.with_face(FontFace::BoldItalic);

        assert_ne!(
            engine.text_width("Hamburgefonstiv", bold),
            engine.text_width("Hamburgefonstiv", regular)
        );
        let regular_glyph = engine.rasterize('l', regular).expect("regular glyph");
        assert_ne!(
            engine.rasterize('l', italic).expect("italic glyph"),
            regular_glyph
        );
        assert_ne!(
            engine
                .rasterize('B', bold_italic)
                .expect("bold italic glyph")
                .coverage,
            regular_glyph.coverage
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

    #[test]
    fn named_web_font_overrides_generic_family() {
        let engine = TextEngine::embedded();
        let base = TextStyle::new(16.0).with_family(FontFamily::Monospace);
        let before = engine.text_width("WWWW", base);

        let web = WebFont::new("MyFont", FontFace::Regular, EMBEDDED_REGULAR.to_vec());
        let engine = engine.with_web_fonts(vec![web]);
        let named = base.with_family_name(Some("myfont"));
        let after = engine.text_width("WWWW", named);

        // Named family (sans regular) should differ from monospace generic.
        assert!((before - after).abs() > 0.1);
        // Unknown name falls back to generic family.
        let fallback = base.with_family_name(Some("Nope"));
        assert!((engine.text_width("WWWW", fallback) - before).abs() < 0.01);
    }

    #[test]
    fn named_family_stack_uses_the_first_available_font() {
        let engine = TextEngine::embedded();
        let base = TextStyle::new(16.0).with_family(FontFamily::SansSerif);
        let generic = engine.text_width("WWWW", base);
        let web = WebFont::new(
            "Quicksand",
            FontFace::Regular,
            EMBEDDED_MONO_REGULAR.to_vec(),
        );
        let engine = engine.with_web_fonts(vec![web]);

        let stack = [
            "Caviar Dreams".to_owned().into_boxed_str(),
            "Quicksand".to_owned().into_boxed_str(),
        ];
        let used = engine.text_width("WWWW", base.with_family_names(&stack));
        assert!((used - generic).abs() > 0.1, "second font should be used");

        let missing = [
            "Caviar Dreams".to_owned().into_boxed_str(),
            "Unknown Font".to_owned().into_boxed_str(),
        ];
        assert!(
            (engine.text_width("WWWW", base.with_family_names(&missing)) - generic).abs() < 0.01
        );
    }
}
