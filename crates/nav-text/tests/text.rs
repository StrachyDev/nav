// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_text::{
    EMBEDDED_MONO_REGULAR, EMBEDDED_REGULAR, FontFace, FontFamily, TextEngine, TextStyle, WebFont,
};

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
    assert!((engine.text_width("WWWW", base.with_family_names(&missing)) - generic).abs() < 0.01);
}
