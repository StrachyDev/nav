// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-regexp.js > tests/data/regexp.tsv
// Generates tests/data/regexp.tsv: regular expressions, built with
// `new RegExp` and `RegExp` (literals have their own table, made by
// tests/data/gen-regexp-literals.js), their syntax
// errors, matching, `lastIndex`, the `RegExp.prototype` methods and getters,
// the string methods that take them, and how `console.log` shows them, run
// by Node.js in a fresh realm each. Columns and the normalization of stacks
// as in tests/data/gen-exceptions.js.
"use strict";
const util = require("util");
const vm = require("vm");

const q = JSON.stringify;
// The match of `pattern` with `flags` in `input`, as a string:
// `index:part|part` with `~` for a group that did not match, and the
// characters outside printable ASCII escaped.
const ex = (pattern, flags, input) =>
  `let m = new RegExp(${q(pattern)}, ${q(flags)}).exec(${q(input)}); ` +
  `let esc = (s) => s.replace(new RegExp("[^ -~]", "gu"), (c) => "\\u{" + c.codePointAt(0).toString(16) + "}"); ` +
  `m === null ? "null" : esc(m.index + ":" + m.map((x) => x === undefined ? "~" : x).join("|"))`;
// Whether `pattern` with `flags` matches `input`.
const test = (pattern, flags, input) => `new RegExp(${q(pattern)}, ${q(flags)}).test(${q(input)})`;
// Just builds it: its source, or its error.
const make = (pattern, flags) => `String(new RegExp(${q(pattern)}${flags === undefined ? "" : ", " + q(flags)}))`;

const cases = [];
const add = (...sources) => cases.push(...sources);

// Syntax errors, one or more per message of V8, and the Annex B forms that
// are not errors without `u`.
for (const [pattern, flags] of [
  ["(", ""], ["(", "g"], ["(", "yig"], ["a)", ""], [")", ""], ["*", ""], ["a**", ""], ["a???", ""], ["+a", ""], ["?", ""],
  ["^*", ""], ["$+", ""], ["\\b*", ""], ["\\B{2}", ""], ["a|*", ""], ["x{1}{2}", ""], ["{1}", ""], ["{1,}", ""], ["a{2,1}", ""],
  ["a{2,1}", "u"], ["a{,5}", ""], ["a{,5}", "u"], ["a{", "u"], ["a{1", "u"], ["a{1,2", "u"], ["}", "u"], ["]", "u"], ["{", "u"],
  ["\\", ""], ["a\\", "u"], ["[\\", ""], ["[a", ""], ["[", "u"], ["[b-a]", ""], ["[z-a]", "u"], ["[a--]", ""], ["[--a]", ""],
  ["[\\d-a]", "u"], ["[a-\\d]", "u"], ["[\\s-\\d]", "u"], ["[\\w-]", "u"], ["[-\\w]", "u"],
  ["(?<=a)*", ""], ["(?<!a)+", ""], ["(?=a)*", "u"], ["(?!a)?", "u"], ["(?<=a)?", "u"], ["(?=a)*", ""], ["(?=a){2}", ""],
  ["(?", ""], ["(?:", ""], ["(?<", ""], ["(?<=", ""], ["(?<!", ""], ["(?=", ""], ["(?a)", ""], ["(?i)", ""], ["(?i", ""],
  ["(?i=a)", ""], ["(?i!a)", ""], ["(?i<a>a)", ""], ["(?-:a)", ""], ["(?i-i:a)", ""], ["(?--i:a)", ""], ["(?ii:a)", ""],
  ["(?i-:a)", ""], ["(?-i:a)", ""], ["(?ims-:a)", ""], ["(?m-is:a)", ""], ["(?x:a)", ""], ["(?i-m)", ""],
  ["(?<a>x)(?<a>y)", ""], ["(?<a>x)|(?<a>y)", ""], ["((?<a>x)|(?<a>y))(?<a>z)", ""], ["(?:(?<a>x)|(?<a>y))\\k<a>", ""],
  ["(?<a>(?<a>x))", ""], ["(?<a>y|(?<a>x))", ""], ["(?<b>q)(?:(?<a>x)|y)(?<a>z)", ""],
  ["(?<1a>x)", ""], ["(?<a-b>x)", ""], ["(?<a", ""], ["(?<>x)", ""], ["(?<a\\x62>x)", ""], ["(?<\\u{61}>x)", ""],
  ["(?<\\u{61>x)", ""], ["(?<a\\u005c>x)", ""], ["(?<$_0>x)", ""], ["(?<a\\u0062>x)", "u"],
  ["\\k<a>", ""], ["\\k<a", ""], ["\\k", ""], ["\\k", "u"], ["\\k<a>", "u"], ["\\k<a>(?<b>x)", ""], ["\\k(?<b>x)", ""],
  ["(?<a>x)\\k", ""], ["(?<a>x)\\k<a", ""], ["(?<a>x)\\k<b", "u"], ["(?<a>x)(?<b>y)\\k<c>", ""], ["[\\k](?<a>x)", ""],
  ["\\k<a>[\\k]", "u"], ["[\\k]", ""],
  ["\\1", "u"], ["\\2(a)", "u"], ["[\\1]", "u"], ["[\\00]", "u"], ["\\00", "u"], ["\\01", "u"], ["[\\8]", "u"], ["[\\08]", "u"],
  ["\\8", "u"], ["\\c", "u"], ["[\\c]", "u"], ["\\c0", "u"], ["[\\c0]", "u"], ["\\x1", "u"], ["\\x", "u"], ["\\u12", "u"],
  ["\\u{", "u"], ["\\u{}", "u"], ["\\u{110000}", "u"], ["\\u{10FFFF}", "u"], ["\\u{0000000041}", "u"], ["\\a", "u"],
  ["\\-", "u"], ["[\\-]", "u"], ["\\_", "u"], ["[\\_]", "u"], ["[\\B]", "u"], ["\\/", "u"], ["\\$\\^\\.\\*\\+\\?\\(\\)\\[\\]\\{\\}\\|", "u"],
  ["\\e", ""], ["\\ ", ""], ["\\-", ""], ["\\a\\e\\g\\h\\i\\j\\l\\m\\o\\q\\y\\z", ""], ["\\p{L}", ""], ["\\P", ""],
  ["a{99999999999}", ""], ["a{2,99999999999}", ""], ["a{1}?", ""], ["a{1,}?", ""], ["(|)*", ""], ["()*", ""], ["(?:a{0})*", ""],
  ["a|", ""], ["|", ""], ["", ""], ["(?:)", ""], ["[]", ""], ["[^]", ""], ["[]]", ""], ["[]]", "u"], ["[[]", ""], ["\\]", "u"],
]) {
  add(make(pattern, flags));
}
for (const flags of ["gg", "x", "uv", "dd", "ii", "G", "g ", " ", "gimsuyd", "dgimsuy", "yd", "vv", "uvg", "gvx"]) {
  add(`String(new RegExp("a", ${q(flags)}))`);
}
add(`let r; try { new RegExp("a", "z"); } catch (e) { r = e instanceof SyntaxError && e.name + ": " + e.message; } r`);
add(`let r; try { RegExp("(?<x>"); } catch (e) { r = String(e) + "|" + (e instanceof SyntaxError); } r`);
add(`new RegExp("(")`, `RegExp("[", "u")`, `new RegExp("a", "q")`);

// Matching.
for (const [pattern, flags, input] of [
  // Characters, classes and escapes.
  ["abc", "", "xabcx"], ["a.c", "", "a\nc"], ["a.c", "s", "a\nc"], ["a.c", "", "a\u2028c"], ["a.c", "", "a\rc"], [".", "", "\u2029"],
  ["[^]", "", "\n"], ["[]", "", "a"], ["\\d+", "", "ab123c"], ["\\D+", "", "12ab3"], ["\\w+", "", "  héllo_1"], ["\\W+", "", "ab, cd"],
  ["\\s+", "", "a \t\n\v\f\r\u00a0\u1680\u2000\u200a\u2028\u2029\u202f\u205f\u3000\ufeffb"], ["\\S+", "", "  ab  "],
  ["\\s", "", "\u180e"], ["\\s", "", "\u200b"], ["[\\s\\S]+", "", "a\nb"], ["[\\d-z]+", "", "1-z2"], ["[a-\\d]+", "", "-a1"],
  ["[\\w-]+", "", "a-b c"], ["[-a]+", "", "-a-"], ["[a-]+", "", "a--"], ["[a-c-e]+", "", "b-e"], ["[\\b]", "", "a\bb"],
  ["[\\B]", "", "aB"], ["\\cJ", "", "a\nb"], ["\\cj", "", "a\nb"], ["\\c1", "", "\\c1"], ["[\\c1]", "", "\x11"], ["[\\c_]", "", "\x1f"],
  ["[\\c]", "", "c"], ["[\\c]", "", "\\"], ["\\c", "", "a\\c"], ["\\c*", "", "\\ccc"], ["\\0", "", "a\0"], ["[\\0]", "", "\0"],
  ["\\0", "u", "\0"], ["\\08", "", "\x008"], ["[\\08]", "", "8"], ["\\8", "", "8"], ["\\18", "", "\x018"], ["\\377", "", "\xff"],
  ["\\400", "", "\x200"], ["\\101", "", "A"], ["(a)\\2", "", "a\x02"], ["\\2(a)(b)", "", "ab"], ["[\\1]", "", "\x01"],
  ["\\x41\\x4a", "", "AJ"], ["\\x4", "", "x4"], ["\\u0041", "", "A"], ["\\u004", "", "u004"], ["\\u{41}", "", "u".repeat(41)],
  ["\\u{41}", "u", "A"], ["\\u{1F600}", "u", "x😀"], ["\\uD83D\\uDE00", "u", "😀"], ["\\uD83D\\uDE00", "", "😀"],
  ["\\uD83D\\u{DE00}", "u", "😀"], ["[\\uD83D\\uDE00]", "u", "😀"], ["^[😀]$", "", "😀"], ["^[😀]$", "u", "😀"],
  ["😀{2}", "", "😀😀"], ["😀{2}", "u", "😀😀"], ["^.$", "u", "😀"], ["^.$", "", "😀"], ["^..$", "", "😀"], ["[😀-😂]", "u", "😁"],
  ["\\p{L}", "", "p{L}"], ["\\P", "", "P"], ["a{,5}", "", "a{,5}"], ["a{1,2", "", "a{1,2"], ["x{2}", "", "xxx"], ["x{2,}", "", "xxxx"],
  ["x{1,3}", "", "xxxx"], ["x{0}", "", "x"], ["x{0,0}y", "", "xy"], ["]", "", "a]"], ["}", "", "}"], ["{", "", "{"],
  ["\\$", "", "a$"], ["\\/", "", "/"], ["/", "", "a/b"],
  // Quantifiers.
  ["a*", "", "aaa"], ["a*?", "", "aaa"], ["a+?", "", "aaa"], ["a??", "", "a"], ["a{2,3}?", "", "aaaa"], ["(a+)+b", "", "aaab"],
  ["(a|ab)(c|bcd)(d*)", "", "abcd"], ["(a*)*", "", "b"], ["(a*)+", "", "b"], ["(a*)*b", "", "aab"], ["(a?)*?b", "", "aab"],
  ["(?:a?)*?b", "", "ab"], ["(a?){2,}?b", "", "ab"], ["(a?){3}", "", "aa"], ["(?:a|b?)*?c", "", "abc"], ["(a|)*", "", "aa"],
  ["(?:(a)|b)*", "", "ab"], ["(?:(a)|(b))+", "", "ab"], ["^(?:(a)|b)*$", "", "ab"], ["(z)((a+)?(b+)?(c))*", "", "zaacbbbcac"],
  ["(a)|\\1b", "", "b"], ["(a)?(?:\\1b)", "", "b"], ["(a)\\1*", "", "aaa"], ["(a\\1)", "", "aa"], ["(a\\1*)", "", "aa"],
  ["(a\\1b*)", "", "abbb"], ["(a\\1\\1*)", "", "abbb"], ["((a)|b)+", "", "ab"], ["(?:(?=(a))a)*b", "", "aab"],
  ["(?=(a+))a*b\\1", "", "baaabac"], ["(?=(a+))", "", "baaabac"], ["(.*?)a(?!(a+)b\\2c)\\2(.*)", "", "baaabaac"],
  ["(?:x*)*y", "", "xxxz"], ["(x*)*?y", "", "xxy"], ["([a-c]*)\\1", "", "abcabc"], ["(\\w+)\\s\\1", "", "hello hello"],
  ["a{3,}?", "", "aaaaa"], ["(?:ab){2}", "", "abababab"], ["(ab){0,}c", "", "ababc"], [".*foo", "", "xfooxfoo"], [".*?foo", "", "xfooxfoo"],
  ["(\\d{1,3})(?=(\\d{3})+$)", "", "1234567"], ["^(a+)\\1*,\\1+$", "", "aaaaaaaaaa,aaaaaaaaaaaaaaa"],
  // Assertions.
  ["^a", "", "ba"], ["^a", "m", "b\na"], ["a$", "", "a\nb"], ["a$", "m", "a\nb"], ["^$", "m", "a\n\nb"], ["^", "gm", "a\rb"],
  ["$", "m", "a\u2028b"], ["\\bfoo\\b", "", "a foo."], ["\\Boo\\B", "", "foobar"], ["\\b", "", ""], ["\\B", "", ""], ["^\\b", "", "a"],
  ["\\b.", "u", "ſ"], ["\\b.", "ui", "ſ"], ["\\b.", "ui", "\u212a"], ["\\B.", "ui", "aſ"], ["(?i:\\b).", "u", "\u212a"],
  ["(?<=\\$)\\d+", "", "cost $42"], ["(?<!\\$)\\d+", "", "$42 17"], ["(?<=(\\d+)(\\d+))$", "", "1053"], ["(?<=\\1(a))b", "", "aab"],
  ["(?<!(a))b", "", "cb"], ["(?<=a(?=b)b)c", "", "abc"], ["(?<=^|,)\\w", "g", "a,b"], ["(?=a)b", "", "ab"], ["(?!a)\\w", "", "ab"],
  ["(?<=(a)(b))c", "", "abc"], ["(?<=([ab])+)c", "", "abc"], ["(?<=(?<x>a)\\k<x>)b", "", "aab"], ["(?<=a{2})b", "", "aab"],
  ["(?<=a+?)b", "", "aab"], ["(?<=(a+?))b", "", "aab"], ["(?<=\\b)a", "", " a"], ["(?<=😀)a", "u", "😀a"], ["(?<=.)a", "u", "😀a"],
  ["(?<=.)a", "", "😀a"], ["(?<=^a*)b", "", "aab"], ["(?=(a))?", "", "a"], ["(?!a){0}b", "", "b"], ["(?=a){2}a", "", "a"],
  // Case-insensitive.
  ["abc", "i", "ABC"], ["[a-z]+", "i", "AbC"], ["[^a-z]", "i", "K"], ["\\u212a", "i", "k"], ["\\u212a", "ui", "k"], ["k", "ui", "\u212a"],
  ["[a-z]", "i", "\u212a"], ["[a-z]", "ui", "\u212a"], ["[a-z]", "i", "ſ"], ["s", "ui", "ſ"], ["s", "i", "ſ"], ["ß", "i", "\u1e9e"],
  ["ß", "ui", "\u1e9e"], ["\\u0390", "ui", "\u1fd3"], ["\\u0390", "i", "\u1fd3"], ["σ", "i", "ς"], ["Σ", "i", "ς"], ["ς", "ui", "Σ"],
  ["\\w", "i", "\u212a"], ["\\W", "i", "\u212a"], ["\\w", "ui", "ſ"], ["\\W", "ui", "ſ"], ["\\W", "ui", "S"], ["[\\W]", "ui", "ſ"],
  ["[^\\W]", "ui", "ſ"], ["[^\\w]", "ui", "ſ"], ["(a)\\1", "i", "aA"], ["(ß)\\1", "ui", "ßẞ"], ["(ßs)\\1", "ui", "ßssß"],
  ["(?i:a)b", "", "AB"], ["(?i:a)b", "", "Ab"], ["(?-i:a)b", "i", "AB"], ["(?-i:a)b", "i", "aB"], ["a(?i)b", "", "ab"],
  ["(?m:^b)", "", "a\nb"], ["(?s:.)", "", "\n"], ["(?-s:.)", "s", "\n"], ["(?i:[a-z])", "", "Q"], ["(?i:\\w)", "u", "ſ"],
  ["İ", "i", "i"], ["i", "i", "İ"], ["ı", "i", "I"], ["ǅ", "i", "ǆ"], ["ǅ", "i", "Ǆ"], ["Ω", "i", "\u2126"], ["Å", "i", "\u212b"],
  ["\\u{10400}", "ui", "\u{10428}"], ["\\u{10400}", "i", "\u{10428}"], ["[\\u{10400}-\\u{10410}]", "ui", "\u{10430}"],
  ["\\u{1E921}", "ui", "\u{1E943}"], ["ꭰ", "ui", "Ꭰ"], ["ꭰ", "i", "Ꭰ"], ["ϐ", "ui", "β"], ["ϐ", "i", "β"],
  // Unicode mode and surrogates.
  ["\\udf06", "u", "\ud834\udf06"], ["^\\udf06", "", "\ud834\udf06"], ["^[^x]$", "u", "😀"], ["^[^x]$", "", "😀"], ["\\S", "u", "😀"],
  ["(?:)", "gu", "😀"], ["\\W", "u", "😀"], ["(.)(.)", "u", "😀😁"], ["[😀]", "u", "x😀"], ["😀+", "u", "😀😀"],
  // Named groups.
  ["(?<year>\\d{4})-(?<month>\\d{2})", "", "on 2024-05"], ["(?<a>.)\\k<a>", "", "abb"], ["(?<a>.)\\k<a>", "u", "aa"],
  ["\\k<a>(?<a>b)\\k<a>", "", "bb"], ["(?<a>a\\k<a>)", "", "a"], ["(?<a>x)|(?<a>y)", "", "y"], ["(?:(?<a>x)|(?<a>y))\\k<a>", "", "yy"],
  ["(?<a>x)|(?<a>y)|(?<b>z)", "", "z"], ["(?<a\\u003e>x)", "", ">x"], ["(?<\\u0061>x)\\k<a>", "", "xx"], ["\\k<a", "", "k<a"],
  ["\\k<a>", "", "k<a>"], ["\\k", "", "k"], ["(?<__proto__>x)", "", "x"],
]) {
  add(ex(pattern, flags, input));
}
for (const [pattern, flags, input] of [
  // V8 builds \w and \W with the i of the group opened last.
  ["(?i:)\\w", "u", "ſ"], ["\\w", "u", "ſ"], ["(?i:)(?:)\\w", "u", "ſ"], ["(?i:(?:))\\w", "u", "ſ"], ["(?i:)[\\w]", "u", "ſ"], ["(?i:)[\\W]", "u", "s"], ["(?i:)\\W", "u", "ſ"], ["(?i:)\\b", "u", "ſ"], ["(?-i:)\\w", "ui", "ſ"], ["(?-i:)\\W", "ui", "ſ"], ["(?-i:)\\W", "ui", "s"], ["(?i:)\\w", "", "ſ"], ["(?i:a)b\\w", "u", "abſ"], ["(?i:a)(b)\\w", "u", "abſ"], ["((?i:a))\\w", "u", "aſ"], ["(?i:)\\d", "u", "1"], ["(?i:)[a-z]", "u", "ſ"], ["(?i:)[s]", "u", "ſ"], ["(?i:x)|\\w", "u", "K"], ["(?=(?i:))\\w", "u", "K"],
  ["a", "", "A"], ["a", "i", "A"], ["^abc$", "", "abc\n"], ["^abc$", "m", "x\nabc\ny"], ["\\bis\\b", "", "this is"],
  ["(?<!\\w)is", "", "this is"], ["a(?=b)", "", "ac"], ["[^\\d\\s]", "", "1 2"], ["^.*$", "", "a\nb"], ["^.*$", "s", "a\nb"],
  ["(?:)", "", ""], ["x*", "y", "y"],
]) {
  add(test(pattern, flags, input));
}

// The groups and indices of a match.
const show = (source) => `let m = ${source}; JSON.stringify(m) + "|" + m.index + "|" + m.input + "|" + JSON.stringify(m.groups) + "|" + JSON.stringify(m.indices)`;
add(
  show(`new RegExp("(?<y>\\\\d+)-(?<m>\\\\d+)?", "d").exec("x12-")`),
  show(`new RegExp("(a)|(b)", "d").exec("b")`),
  show(`new RegExp("(?<x>a)|(?<x>b)", "d").exec("b")`),
  show(`new RegExp("(?<x>a)|(?<y>b)", "").exec("b")`),
  show(`new RegExp("", "d").exec("")`),
  show(`new RegExp("😀(.)", "du").exec("a😀b")`),
  `let m = new RegExp("(?<a>.)", "d").exec("z"); m.indices.groups.a === m.indices[1]`,
  `let m = new RegExp("(?<a>.)").exec("z"); [Object.getPrototypeOf(m.groups) === null, Object.keys(m).join(), m.length].join("|")`,
  `let m = new RegExp("a", "d").exec("a"); Object.keys(m).join() + "|" + Object.keys(m.indices).join()`,
  `let m = new RegExp("(?<b>x)(?<a>y)").exec("xy"); Object.keys(m.groups).join()`,
  `let m = new RegExp("(?<a>x)|(?<b>y)|(?<a>z)").exec("z"); JSON.stringify(m.groups) + Object.keys(m.groups).join()`,
  `let m = new RegExp("(?<__proto__>x)").exec("x"); [m.groups.__proto__, Object.keys(m.groups).join()].join("|")`,
  `Array.isArray(new RegExp("a").exec("a"))`,
  `new RegExp("a").exec("b") === null`,
);
add(
  `console.log(new RegExp("a").exec("ba"))`,
  `console.log(new RegExp("(?<x>a)", "d").exec("ba"))`,
  `console.log(new RegExp("(?<x>a)|(?<y>b)", "d").exec("b"))`,
  `console.log(new RegExp("(a)(b)?").exec("a"))`,
  `console.log("a1b2".match(new RegExp("\\\\d", "g")))`,
  `console.log("ab".split(new RegExp("(?:)")))`,
);

// lastIndex, global and sticky.
add(
  `let re = new RegExp("a", "g"); [re.test("aa"), re.lastIndex, re.test("aa"), re.lastIndex, re.test("aa"), re.lastIndex].join()`,
  `let re = new RegExp("a"); re.lastIndex = 5; [re.test("aa"), re.lastIndex].join()`,
  `let re = new RegExp("a", "g"); re.lastIndex = 5; [re.test("aa"), re.lastIndex].join()`,
  `let re = new RegExp("a", "g"); re.lastIndex = -1; [re.test("a"), re.lastIndex].join()`,
  `let re = new RegExp("a", "g"); re.lastIndex = "1"; [re.test("aa"), re.lastIndex].join()`,
  `let re = new RegExp("a", "g"); re.lastIndex = 1.9; [re.exec("aaa").index, re.lastIndex].join()`,
  `let re = new RegExp("a", "g"); re.lastIndex = NaN; [re.exec("aaa").index, re.lastIndex].join()`,
  `let re = new RegExp("a", "g"); re.lastIndex = Infinity; [re.exec("aaa"), re.lastIndex].join()`,
  `let re = new RegExp("a", "g"); re.lastIndex = null; [re.exec("aaa").index, re.lastIndex].join()`,
  `let re = new RegExp("a", "g"); re.lastIndex = {}; [re.exec("aaa").index, re.lastIndex].join()`,
  `let re = new RegExp("a", "y"); [re.test("ba"), re.lastIndex, re.test("ab"), re.lastIndex, re.test("ab"), re.lastIndex].join()`,
  `let re = new RegExp("a", "gy"); "aaba".replace(re, "x")`,
  `let re = new RegExp("a", "y"); re.lastIndex = 2; [re.exec("aba"), re.lastIndex].join()`,
  `let re = new RegExp("^a", "y"); re.lastIndex = 1; [re.test("aa"), re.lastIndex].join()`,
  `let re = new RegExp("^a", "my"); re.lastIndex = 2; [re.test("a\\na"), re.lastIndex].join()`,
  `let re = new RegExp("😀", "gu"); re.lastIndex = 1; let m = re.exec("😀"); [m.index, re.lastIndex].join()`,
  `let re = new RegExp("(?:)", "gu"); re.lastIndex = 1; let m = re.exec("😀"); [m.index, re.lastIndex].join()`,
  `let re = new RegExp(".", "gu"); re.lastIndex = 1; let m = re.exec("😀x"); [m.index, m[0], re.lastIndex].join()`,
  `let re = new RegExp("x", "gu"); re.lastIndex = 1; let m = re.exec("😀x"); [m.index, re.lastIndex].join()`,
  `let re = new RegExp("😀", "yu"); re.lastIndex = 1; let m = re.exec("😀"); [m && m.index, re.lastIndex].join()`,
  `let re = new RegExp("(?:)", "g"); let out = []; let m; while ((m = re.exec("ab")) !== null && out.length < 5) { out.push(m.index); re.lastIndex++; } out.join()`,
  `let re = new RegExp("a+", "g"); let out = []; let m; while ((m = re.exec("aa ba aaa")) !== null) out.push(m.index + ":" + m[0]); out.join()`,
  `let re = new RegExp("a"); re.lastIndex = 3; re.exec("a"); re.lastIndex`,
  `let re = new RegExp("b", "g"); "abc".search(re); re.lastIndex`,
  `let re = new RegExp("b", "g"); re.lastIndex = 2; ["abcb".search(re), re.lastIndex].join()`,
  `let re = new RegExp("a", "g"); re.lastIndex = -0; "aba".search(re); 1 / re.lastIndex`,
  `let re = new RegExp("a", "g"); re.lastIndex = 1; "aa".match(re); re.lastIndex`,
  `let re = new RegExp("a", "g"); re.lastIndex = 1; "aa".replace(re, "b") + re.lastIndex`,
  `let re = new RegExp("a"); re.lastIndex = 1; "aa".replace(re, "b") + re.lastIndex`,
  `let re = new RegExp("a", "y"); re.lastIndex = 1; "aa".replace(re, "b") + re.lastIndex`,
  `let re = new RegExp("a", "y"); re.lastIndex = 1; "ba".split(re).join("|") + re.lastIndex`,
  `let re = new RegExp("a"); re.lastIndex = 7; delete re.lastIndex`,
  `let re = new RegExp("a"); [re.hasOwnProperty("lastIndex"), Object.keys(re).length, Object.getOwnPropertyNames(re).join(), "lastIndex" in re].join()`,
  `"use strict"; let re = new RegExp("a"); let r; try { delete re.lastIndex; } catch (e) { r = String(e); } r`,
  `let re = new RegExp("a", "g"); re.lastIndex = 1; re.lastIndex++; re.lastIndex`,
);

// RegExp itself.
add(
  `typeof RegExp`, `RegExp.name`, `RegExp.length`, `RegExp.prototype.constructor === RegExp`, `Object.getPrototypeOf(RegExp.prototype) === Object.prototype`,
  `typeof new RegExp("a")`, `new RegExp("a") instanceof RegExp`, `new RegExp("a") instanceof Object`, `Object.getPrototypeOf(new RegExp("a")) === RegExp.prototype`,
  `new RegExp("a").constructor === RegExp`, `Object.prototype.toString.call(new RegExp("a"))`, `Object.prototype.toString.call(RegExp.prototype)`,
  `let re = new RegExp("a"); RegExp(re) === re`, `let re = new RegExp("a"); new RegExp(re) === re`, `let re = new RegExp("a", "g"); RegExp(re, "i").flags`,
  `let re = new RegExp("a", "gim"); new RegExp(re).flags + new RegExp(re).source`, `let re = new RegExp("a", "g"); RegExp(re, undefined) === re`,
  `let re = new RegExp("a"); re.constructor = Object; RegExp(re) === re`, `let re = new RegExp("a"); re.lastIndex = 3; new RegExp(re).lastIndex`,
  `String(new RegExp())`, `String(RegExp())`, `String(new RegExp(undefined))`, `String(new RegExp(undefined, undefined))`, `String(new RegExp(null))`,
  `String(new RegExp(123))`, `String(new RegExp(true, "g"))`, `String(new RegExp(["a", "b"]))`, `String(new RegExp({}))`, `String(new RegExp("a", undefined))`,
  `String(new RegExp("/"))`, `String(new RegExp("a/b"))`, `String(new RegExp("\\\\/"))`, `String(new RegExp("[/]"))`, `String(new RegExp("[]/]"))`,
  `String(new RegExp("\\n"))`, `new RegExp("\\n").source`, `new RegExp("\\\\\\n").source`, `new RegExp("\\r\\u2028\\u2029").source.length`,
  `new RegExp("\\n/\\r\\u2028\\u2029[/]\\\\/\\\\\\n").source`, `new RegExp("\\\\\\n").test("\\n")`, `new RegExp("[\\n]").source`,
  `new RegExp("").source`, `new RegExp("(?:)").source`, `new RegExp("", "gimsuyd").flags`, `RegExp("a", "yd").toString()`,
  `let re = new RegExp("a", "dgimsuy"); [re.hasIndices, re.global, re.ignoreCase, re.multiline, re.dotAll, re.unicode, re.unicodeSets, re.sticky].join()`,
  `let re = new RegExp("a"); [re.hasIndices, re.global, re.ignoreCase, re.multiline, re.dotAll, re.unicode, re.unicodeSets, re.sticky].join()`,
  `[RegExp.prototype.source, RegExp.prototype.flags, RegExp.prototype.global, RegExp.prototype.sticky, String(RegExp.prototype)].join("|")`,
  `RegExp.prototype.toString.call({source: "x", flags: "q"})`, `RegExp.prototype.toString.call({})`,
  `let r; try { RegExp.prototype.toString.call(1); } catch (e) { r = String(e); } r`,
  `let r; try { RegExp.prototype.toString.call(null); } catch (e) { r = String(e); } r`,
  `let r; try { Object.create(RegExp.prototype).source; } catch (e) { r = String(e); } r`,
  `let r; try { Object.create(RegExp.prototype).global; } catch (e) { r = String(e); } r`,
  `let r; try { Object.create(RegExp.prototype).flags; } catch (e) { r = String(e); } r`,
  `let r; try { String(Object.create(RegExp.prototype)); } catch (e) { r = String(e); } r`,
  `let o = Object.create(RegExp.prototype); let r; try { "abc".split(o); } catch (e) { r = String(e); } r`,
  `let o = Object.create(RegExp.prototype); let r; try { "abc".match(o); } catch (e) { r = String(e); } r`,
  `let o = Object.create(RegExp.prototype); let r; try { new RegExp(o); } catch (e) { r = String(e); } r`,
  `let r; try { "abc".match(RegExp.prototype); } catch (e) { r = String(e); } r`,
  `let re = new RegExp("a", "g"); re.source = "x"; re.global = false; re.flags = "y"; [re.source, re.global, re.flags].join()`,
  `"use strict"; let re = new RegExp("a"); let r; try { re.source = "x"; } catch (e) { r = String(e); } r`,
  `"use strict"; let re = new RegExp("a"); let r; try { re.global = true; } catch (e) { r = String(e); } r`,
  `[typeof new RegExp("a").exec, typeof new RegExp("a").compile, "compile" in new RegExp("a"), "source" in new RegExp("a"), "sticky" in RegExp.prototype].join()`,
  `new RegExp("a").hasOwnProperty("source")`, `RegExp.prototype.hasOwnProperty("source")`, `RegExp.prototype.hasOwnProperty("exec")`,
  `RegExp.prototype.exec === new RegExp("a").exec`, `new RegExp("a").test === RegExp.prototype.test`,
  `JSON.stringify(new RegExp("a"))`, `JSON.stringify({r: new RegExp("a", "g")})`, `Object.keys(new RegExp("a")).length`,
  `new RegExp("a", "g") + ""`, `[new RegExp("a"), new RegExp("b", "g")].join()`, `\`\${new RegExp("a")}\``, `new RegExp("a") == "/a/"`,
  `new RegExp("a") === new RegExp("a")`, `String(new RegExp("x")) + 1`, `+new RegExp("1")`, `new RegExp("a") < new RegExp("b")`,
  `let re = new RegExp("a"); re.x = 1; [re.x, Object.keys(re).join()].join()`, `let re = new RegExp("a"); re.self = re; re.self === re`,
  `let re = new RegExp("a"); Object.setPrototypeOf(re, null); let r; try { String(re); } catch (e) { r = String(e); } r`,
  `let re = new RegExp("a"); re.exec = () => null; re.test("a")`, `let re = new RegExp("a"); re.exec = 5; re.test("a")`,
  `let re = new RegExp("a"); re.exec = () => 5; let r; try { re.test("a"); } catch (e) { r = String(e); } r`,
  `let re = new RegExp("a"); re.exec = () => "x"; let r; try { "a".match(re); } catch (e) { r = String(e); } r`,
  `let re = new RegExp("a"); re.exec = () => ({0: "zz", index: 0, length: 1}); "abc".replace(re, "[$&]")`,
  `let re = new RegExp("a"); re.exec = function () { return null; }; "abc".search(re)`,
  `let re = new RegExp("a"); let calls = 0; re.exec = function (s) { calls++; return RegExp.prototype.exec.call(this, s); }; [re.test("a"), calls].join()`,
  `let re = new RegExp("a", "g"); let log = []; re.exec = function (s) { log.push(this.lastIndex); return RegExp.prototype.exec.call(this, s); }; "aXa".replace(re, "b") + log.join()`,
  `let re = new RegExp("a", "g"); let n = 0; re.exec = function (s) { return n++ < 2 ? {0: "", index: n, length: 3, 1: "c", 2: undefined} : null; }; "abc".replace(re, "[$1$2]")`,
  `let re = new RegExp("a", "g"); let n = 0; re.exec = function () { return n++ < 1 ? {0: "a", index: 1, length: 1, groups: {k: "K"}} : null; }; "xyz".replace(re, "[$<k>|$<z>]")`,
  `let re = new RegExp("a", "g"); let n = 0; re.exec = function () { return n++ < 1 ? {0: "a", index: 9, length: 1} : null; }; "xyz".replace(re, "[$'|$\`]")`,
  `let re = new RegExp("a", "g"); let n = 0; re.exec = function () { return n++ < 2 ? {0: "a", index: 2 - n, length: 1} : null; }; "xyz".replace(re, "-")`,
  `let re = new RegExp("a", "g"); let n = 0; re.exec = function () { return n++ < 1 ? {0: "a", index: 0, length: 1, groups: null} : null; }; let r; try { "x".replace(re, "$<a>"); } catch (e) { r = String(e); } r`,
  `let re = new RegExp("a", "g"); let n = 0; re.exec = function () { return n++ < 1 ? {0: "", index: 0, length: 1} : null; }; "xyz".replace(re, "-") + re.lastIndex`,
  `let re = new RegExp("b", "g"); re.constructor = undefined; "abcb".split(re).join("|")`,
  `let re = new RegExp("b", "g"); re.constructor = 5; let r; try { "abc".split(re); } catch (e) { r = String(e); } r`,
  `let re = new RegExp("b"); re.constructor = Array; let r; try { "abc".split(re); } catch (e) { r = String(e); } r`,
  `let re = new RegExp("b"); re.constructor = Array; "abc".split(re, 0).length`,
  `let re = new RegExp("b"); re.constructor = function F() {}; "abc".split(re).join("|")`,
);
for (const [method, receiver] of [
  ["exec", "'abc'"], ["exec", "[]"], ["exec", "[1,2]"], ["exec", "(function f(){})"], ["exec", "Object.create(null)"], ["exec", "new Error('x')"],
  ["exec", "{a:1}"], ["exec", "null"], ["exec", "undefined"], ["exec", "true"], ["exec", "Math"], ["exec", "RegExp.prototype"], ["exec", "1"],
  ["test", "1"], ["test", "'abc'"], ["test", "{}"], ["test", "undefined"], ["toString", "1"], ["toString", "undefined"],
]) {
  add(`let r; try { RegExp.prototype.${method}.call(${receiver}, "a"); } catch (e) { r = String(e); } r`);
}

// The string methods.
add(
  `"aaa".replace(new RegExp("a", "g"), "$0|$00|$01|$1|$10|$<x>|$&")`,
  `"abc".replace(new RegExp("(b)"), "$01|$10|$2|$11|$1$")`,
  `"abc".replace(new RegExp("(?<n>b)"), "[$<n>|$<m>|$<n]")`,
  `"abc".replace(new RegExp("b"), "[$\`|$'|$&|$$|$]")`,
  `"abc".replace(new RegExp("(b)(c)?"), "[$2|$1|$3]")`,
  `"abcdefghijkl".replace(new RegExp("(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)(k)"), "$11-$10-$12-$1")`,
  `"abc".replace(new RegExp("(?<a>b)"), "$<a>$<a")`,
  `"abc".replace(new RegExp("b", "g"), "$<a>")`,
  `"a.b.c".replace(new RegExp("\\\\.", "g"), "-")`,
  `"aaa".replace(new RegExp("a*?", "g"), "-")`,
  `"aaa".replace(new RegExp("a*", "g"), "-")`,
  `"abc".replace(new RegExp("", "g"), "-")`,
  `"😀😀".replace(new RegExp("", "gu"), "-")`,
  `"x😀y".replace(new RegExp("(?:)", "gu"), "|")`,
  `"aaa".replace(new RegExp("a"), (m, i, s) => m + i + s)`,
  `"a1b2".replace(new RegExp("(\\\\w)(\\\\d)", "g"), (m, a, b, i, s) => [m, a, b, i, s].join(":") + ";")`,
  `"a-b".replace(new RegExp("(?<x>a)-(?<y>b)"), (m, x, y, i, s, g) => JSON.stringify([m, x, y, i, s, g, Object.getPrototypeOf(g)]))`,
  `"ab".replace(new RegExp("(a)(z)?"), function (m, p1, p2, i, s, g) { return typeof p2 + i + s + typeof g; })`,
  `"ab".replace(new RegExp("(?<k>a)|(?<k>b)", "g"), (m, p1, p2, i, s, g) => "[" + JSON.stringify(g) + "]")`,
  `"ab".replace(new RegExp("a", "g"), () => "$&")`,
  `"ab".replace(new RegExp("a", "g"), () => 5)`,
  `"ab".replace(new RegExp("a", "g"), () => undefined)`,
  `let log = []; "aXa".replace(new RegExp("a", "g"), (m, i) => { log.push(i); return "b"; }) + log.join()`,
  `"aaa".replace(new RegExp("a", "g"), "b$")`,
  `"abc".replace(new RegExp("b"), undefined)`,
  `"abc".replace(new RegExp("b"), null)`,
  `"abc".replace(new RegExp("b"), 42)`,
  `"aaa".replaceAll(new RegExp("a", "g"), "b")`,
  `"aaa".replaceAll(new RegExp("a", "gy"), "b")`,
  `let r; try { "x".replaceAll(new RegExp("x"), "y"); } catch (e) { r = String(e); } r`,
  `let r; try { "x".replaceAll(new RegExp("x", "y"), "y"); } catch (e) { r = String(e); } r`,
  `"a.a".replaceAll(".", "!")`,
  `"xaxa".replaceAll(new RegExp("a", "g"), (m, i) => i)`,
  `let re = new RegExp("a", "g"); re.flags = undefined; "abc".replaceAll(re, "x")`,
  `"abc".match()[0] + "|" + "abc".match().index`,
  `"abc".match(undefined).length`,
  `"abc".match(null)`,
  `"a.c".match(".")[0]`,
  `"abc".match("(")`,
  `"a1b22c333".match(new RegExp("\\\\d+", "g")).join("|")`,
  `"abc".match(new RegExp("x", "g"))`,
  `"abc".match(new RegExp("", "g")).length`,
  `"😀".match(new RegExp("", "gu")).length`,
  `"😀".match(new RegExp("", "g")).length`,
  `"aBc".match(new RegExp("b", "i")).index`,
  `"abc".match(new RegExp("(?<x>b)")).groups.x`,
  `"abc".search()`, `"abc".search("c")`, `"a.c".search(".")`, `"abc".search(new RegExp("x"))`, `"abc".search(new RegExp("c", "g"))`,
  `"abc".search(123)`, `"a123".search(123)`, `"abc".search(null)`, `"null".search(null)`, `"abc".search({})`, `let r; try { "a".search("["); } catch (e) { r = String(e); } r`,
  `"a,b;c".split(new RegExp("[,;]")).join("|")`,
  `"abc".split(new RegExp("(b)|(x)")).map((x) => x === undefined ? "~" : x).join("|")`,
  `"abc".split(new RegExp("b"), 1).join("|")`,
  `"abc".split(new RegExp("b"), 0).length`,
  `"abc".split(new RegExp("(b)"), 2).join("|")`,
  `"abcbd".split(new RegExp("(b)"), 3).join("|")`,
  `"abc".split(new RegExp("b"), -1).join("|")`,
  `"abc".split(new RegExp("b"), 4294967297).join("|")`,
  `"".split(new RegExp("(?:)")).length`,
  `"".split(new RegExp("a")).length`,
  `"".split(new RegExp("a"), 0).length`,
  `"ab".split(new RegExp("(?:)")).join("|")`,
  `"ab".split(new RegExp("(?:)", "u")).join("|")`,
  `"😀x".split(new RegExp("(?:)", "u")).join("|")`,
  `"a b  c".split(new RegExp("\\\\s+")).join("|")`,
  `"abc".split(new RegExp("$")).join("|")`,
  `"abc".split(new RegExp("^")).join("|")`,
  `"abab".split(new RegExp("a", "g")).join("|")`,
  `"abab".split(new RegExp("a", "y")).join("|")`,
  `"AbaB".split(new RegExp("b", "i")).join("|")`,
  `"a1b2c3".split(new RegExp("(\\\\d)")).join("|")`,
  `"test".split(new RegExp("(?=s)")).join("|")`,
  `"test".split(new RegExp("t")).join("|")`,
  `"ab".split(new RegExp("a*?")).join("|")`,
  `"ab".split(new RegExp("a*")).join("|")`,
  `"A<B>bold</B>and<CODE>coded</CODE>".split(new RegExp("<(\\\\/)?([^<>]+)>")).map((x) => x === undefined ? "~" : x).join("|")`,
  `"a,b".split(",").join("|") + "a,b".split(",", 1).join("|")`,
  `"abc".split(undefined).length`,
  `"abc".split(new RegExp("(?<x>b)")).join("|")`,
  `let r; try { String.prototype.match.call(null, "a"); } catch (e) { r = String(e); } r`,
  `let r; try { String.prototype.search.call(undefined, "a"); } catch (e) { r = String(e); } r`,
  `let r; try { String.prototype.replace.call(null, new RegExp("a"), "b"); } catch (e) { r = String(e); } r`,
  `let r; try { String.prototype.split.call(null, new RegExp("a")); } catch (e) { r = String(e); } r`,
  `String.prototype.match.call(12345, new RegExp("3")).index`,
  `String.prototype.replace.call(12345, new RegExp("3"), "x")`,
  `"abc".replace("b", "[$&]")`, `"abc".replace("b", "$1")`, `"abc".split("b").join("|")`, `typeof "".match`, `typeof "".search`,
  `"abcabc".lastIndexOf("c") + "abc".indexOf("b")`,
);

// RegExp.escape.
add(
  `RegExp.escape("1a.b*c/d\\\\e\\t\\n\\v\\f\\r ,-=<>#&!%:;@~'\\\`\\"\\u00a0\\u2028\\ufeff\\u3000😀é_Zz09")`,
  `RegExp.escape("")`, `RegExp.escape("_a")`, `RegExp.escape("a1")`, `RegExp.escape("Z")`, `RegExp.escape("\\u1680\\u2000\\u200a\\u202f\\u205f\\u2029")`,
  `[RegExp.escape.length, RegExp.escape.name, typeof RegExp.escape].join()`,
  `new RegExp(RegExp.escape("a.b*(c)")).test("xa.b*(c)") && !new RegExp(RegExp.escape("a.b")).test("axb")`,
  `let r; try { RegExp.escape(1); } catch (e) { r = String(e); } r`,
  `let r; try { RegExp.escape(); } catch (e) { r = String(e); } r`,
  `let r; try { RegExp.escape(["a"]); } catch (e) { r = String(e); } r`,
);

// Display.
add(
  `console.log(new RegExp("a", "g"), [new RegExp("b")], {r: new RegExp("c", "m")}, {a: {b: {c: {d: new RegExp("x")}}}})`,
  `console.log({a: {b: {c: new RegExp("x")}}})`,
  `console.log({a: {b: {c: [new RegExp("x")]}}})`,
  `console.log([[[new RegExp("x", "g")]]])`,
  `let re = new RegExp("a", "g"); re.x = 1; console.log(re)`,
  `let re = new RegExp("a", "g"); re.x = {y: {z: 1}}; console.log(re); console.log({a: {b: re}}); console.log({a: {b: {c: re}}})`,
  `let re = new RegExp("a"); re.self = re; console.log(re)`,
  `let re = new RegExp("a", "g"); Object.setPrototypeOf(re, null); console.log(re)`,
  `function P() {} let re = new RegExp("a", "g"); Object.setPrototypeOf(re, P.prototype); console.log(re)`,
  `console.log(RegExp.prototype)`,
  `console.log(RegExp)`,
  `console.log(new RegExp("a/b\\n"))`,
  `console.log(new RegExp(""))`,
  `console.log("%s|%o", new RegExp("a", "g"), new RegExp("b"))`,
  `console.log("%O", new RegExp("b", "y"))`,
  `console.log("%d", new RegExp("b", "y"))`,
  `console.log(new RegExp("a").exec("a").groups)`,
  `console.log(String(new RegExp("x", "i")), new RegExp("x", "i").toString())`,
  `console.log([new RegExp("a"), new RegExp("bb"), new RegExp("ccc"), new RegExp("d"), new RegExp("e"), new RegExp("f"), new RegExp("g")])`,
  `console.log({long: new RegExp("a".repeat(70))})`,
  `console.log(new RegExp("a").lastIndex, typeof new RegExp("a").lastIndex)`,
);

const render = v => Array.isArray(v) ? "[" + v.map(renderValue).join(", ") + "]"
  : "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
const renderFunction = f => f.name ? `[Function: ${f.name}]` : "[Function (anonymous)]";
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : typeof x === "function" ? renderFunction(x) : (x !== null && typeof x === "object" ? render(x) : String(x));
const showResult = v => typeof v === "string" ? JSON.stringify(v) : typeof v === "function" ? renderFunction(v) : (v !== null && typeof v === "object" ? render(v) : String(v));
const lines = [];
for (const source of cases) {
  const logged = [];
  let wellFormed = true;
  const log = (...args) => { wellFormed &&= util.format(...args).isWellFormed(); logged.push("log\t" + util.format(...args).replace(/(\n( *)at (?:[^\n()]* \([^\n()]*\)|[^\n ]*:\d+:\d+))+/g, (_, frame, indent) => "\n" + indent + "at <anonymous>")); };
  const context = vm.createContext({ console: { log } });
  const RealmError = vm.runInContext("Error", context);
  let result;
  let script;
  try { script = new vm.Script(source); }
  catch (e) { result = "error\tSyntax\t" + e.message; }
  if (script) {
    try {
      const value = script.runInContext(context);
      wellFormed &&= typeof value !== "string" || value.isWellFormed();
      result = "ok\t" + showResult(value);
    }
    catch (e) {
      result = "error\tUncaught\t" + (e instanceof RealmError ? Error.prototype.toString.call(e) : String(e));
    }
  }
  const line = [...logged, result].join("\n");
  // The engine's strings cannot hold half of a surrogate pair: it refuses
  // these, which tests/regexp.rs checks.
  if (!wellFormed) { process.stderr.write("half of a surrogate pair: " + source + "\n"); process.exitCode = 1; }
  lines.push(JSON.stringify(source) + "\t" + JSON.stringify(line));
}
process.stdout.write(lines.join("\n") + "\n");
process.stderr.write(lines.length + " cases\n");
