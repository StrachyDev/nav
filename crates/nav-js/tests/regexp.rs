// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_js::regexp::charset::{CharSet, canonical, word};
use nav_js::regexp::{Flags, NONE, Regex, escape_source};

fn find(pattern: &str, flags: &str, input: &str) -> Option<Vec<Option<(u32, u32)>>> {
    let flags = Flags::parse(flags).expect("valid flags");
    let regex = Regex::new(pattern, flags).expect("valid pattern");
    let units: Vec<u16> = input.encode_utf16().collect();
    let mut meter = |_: usize| Ok(());
    let slots = regex
        .exec(&units, 0, flags.sticky, &mut meter)
        .expect("no limit")?;
    Some(
        slots
            .chunks(2)
            .map(|pair| (pair[0] != NONE).then_some((pair[0], pair[1])))
            .collect(),
    )
}

#[test]
fn matches_like_javascript() {
    assert_eq!(find("b+", "", "abbbc"), Some(vec![Some((1, 4))]));
    assert_eq!(
        find("(a*)*", "", "b"),
        Some(vec![Some((0, 0)), None]),
        "an empty iteration does not count"
    );
    assert_eq!(
        find("(z)((a+)?(b+)?(c))*", "", "zaacbbbcac"),
        Some(vec![
            Some((0, 10)),
            Some((0, 1)),
            Some((8, 10)),
            Some((8, 9)),
            None,
            Some((9, 10)),
        ])
    );
    assert_eq!(
        find("(?<=(\\d+)(\\d+))$", "", "1053"),
        Some(vec![Some((4, 4)), Some((0, 1)), Some((1, 4))])
    );
    assert_eq!(find("\\u212a", "i", "k"), None);
    assert_eq!(find("\\u212a", "iu", "k"), Some(vec![Some((0, 1))]));
    assert_eq!(find(".", "u", "😀"), Some(vec![Some((0, 2))]));
    assert_eq!(find(".", "", "😀"), Some(vec![Some((0, 1))]));
}

#[test]
fn errors_like_v8() {
    let error = |pattern: &str, flags: &str| {
        Regex::new(pattern, Flags::parse(flags).expect("valid flags"))
            .expect_err(pattern)
            .message()
            .to_owned()
    };
    assert_eq!(
        error("(", "g"),
        "SyntaxError: Invalid regular expression: /(/g: Unterminated group"
    );
    assert_eq!(
        error("a{2,1}", ""),
        "SyntaxError: Invalid regular expression: /a{2,1}/: numbers out of order in {} quantifier"
    );
    assert_eq!(
        error("[\\d-a]", "u"),
        "SyntaxError: Invalid regular expression: /[\\d-a]/u: Invalid character class"
    );
}

#[test]
fn sources_escape_like_v8() {
    assert_eq!(escape_source(""), "(?:)");
    assert_eq!(escape_source("a/b[/]\\/"), "a\\/b[/]\\/");
    assert_eq!(escape_source("\n\\\n\u{2028}"), "\\n\\n\\u2028");
}

#[test]
fn sets_merge_and_complement() {
    let mut set = CharSet::new();
    set.push_range(5, 9);
    set.push_range(0, 2);
    set.push_range(3, 4);
    set.push_range(20, 20);
    set.normalize();
    assert_eq!(set.ranges(), &[(0, 9), (20, 20)]);
    assert_eq!(set.complement(30).ranges(), &[(10, 19), (21, 30)]);
    assert!(set.contains(9) && !set.contains(10) && set.contains(20));
}

#[test]
fn case_classes() {
    assert_eq!(canonical(u32::from('a'), false), u32::from('A'));
    // Without `u`, `ſ` and the Kelvin sign keep their own case.
    assert_eq!(canonical(0x017f, false), 0x017f);
    assert_eq!(canonical(0x212a, false), 0x212a);
    assert_eq!(canonical(0x212a, true), canonical(u32::from('k'), true));
    assert!(word(true).contains(0x017f));
    assert!(!word(false).contains(0x017f));
}
