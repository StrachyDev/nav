// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-surrogates.js > tests/data/surrogates.tsv
// Generates tests/data/surrogates.tsv: strings with lone surrogates (half of
// a surrogate pair without its other half), and regular expressions over
// UTF-16 code units, with the harness of tests/data/gen-symbols.js.
//
// The sources stay ASCII: a lone surrogate is written as an escape. Every
// `\u` of a source is written `@u` below, so that no tool on the way reads
// the escapes of this file as characters. Node.js writes its output in
// UTF-8, each lone surrogate as U+FFFD, so the logged lines are made
// well-formed the same way; a result string shows its lone surrogates
// escaped, as `JSON.stringify` writes them.
const util = require("util");
const vm = require("vm");

const R = String.raw;
// The bidi direction detection of the Closure Library (goog.i18n.bidi),
// which YouTube runs: regular expressions built from strings with lone
// surrogates, without `u`.
const BIDI = R`var ltrChars = "A-Za-z@u00C0-@u00D6@u00D8-@u00F6@u00F8-@u02B8@u0300-@u0590@u0900-@u1FFF@u200E@u2C00-@uD801@uD804-@uD839@uD83C-@uDBFF@uF900-@uFB1C@uFE00-@uFE6F@uFEFD-@uFFFF";
var rtlChars = "@u0591-@u06EF@u06FA-@u08FF@u200F@uD802-@uD803@uD83A-@uD83B@uFB1D-@uFDFF@uFE70-@uFEFC";
var rtlRe = new RegExp("[" + rtlChars + "]");
var ltrRe = new RegExp("[" + ltrChars + "]");
var ltrDirCheckRe = new RegExp("^[^" + rtlChars + "]*[" + ltrChars + "]");
var rtlDirCheckRe = new RegExp("^[^" + ltrChars + "]*[" + rtlChars + "]");
var ltrExitDirCheckRe = new RegExp("[" + ltrChars + "][^" + rtlChars + "]*$");
var rtlExitDirCheckRe = new RegExp("[" + rtlChars + "][^" + ltrChars + "]*$");
var wordSeparatorRe = /\s+/;
var hasNumeralsRe = /[\d@u06f0-@u06f9]/;
var estimateDirection = function (str) {
  var rtlCount = 0, totalCount = 0, hasWeaklyLtr = false;
  var tokens = str.split(wordSeparatorRe);
  for (var i = 0; i < tokens.length; i++) {
    var token = tokens[i];
    if (rtlDirCheckRe.test(token)) { rtlCount++; totalCount++; }
    else if (/^http:\/\/.*/.test(token)) { hasWeaklyLtr = true; }
    else if (ltrRe.test(token)) { totalCount++; }
    else if (hasNumeralsRe.test(token)) { hasWeaklyLtr = true; }
  }
  return totalCount == 0 ? (hasWeaklyLtr ? 1 : 0) : (rtlCount / totalCount > 0.4 ? -1 : 1);
};
var texts = ["Hello world", "Caf@u00e9 cr@u00e8me", "@u05e9@u05dc@u05d5@u05dd", "@u0645@u0631@u062d@u0628@u0627", "@ud83d@ude00", "abc @u05e9@u05dc@u05d5@u05dd @u05e2@u05d5@u05dc@u05dd", "123", "", "@ud802@udc00", "@ud83a@udd00@ud83a@udd01", "@u2c00@ud801@udc00", "@ud801", "@ud803", " @ud83d@ude00 a", "http://x @u05e9"];
`;
const cases = [
  // Literals, and what the lexer pairs.
  R`"@ud801"`, R`'@udc00'`, R`"@ud801".length`, R`"a@ud801b".length`, R`"@u{d801}"`, R`"@u{D83D}@u{DE00}" === "@u{1f600}"`,
  R`"@ud83d@ude00" === "@u{1f600}"`, R`"@ud83d@u{de00}".length`, R`"@ud800@ud800@udc00".length`, R`"@ud800@ud800@udc00".codePointAt(1)`,
  R`"@ud801@u0041"`, R`"@udc00@ud800"`, R`"x@ud801y@udfffz"`, R`"@ud801" + ""`, R`"use strict"; "@ud801".length`,
  R`"@ud800"; "use strict"; (function () { return this; })()`,
  R`"@ud801"
"use strict"; (function () { return this === undefined; })()`,
  "`@ud801`", "`a${1}@udc00`.length", "`@ud83d${''}@ude00`", "`${'@ud83d'}@ude00` === '@u{1f600}'", "`@ud83d@ude00`.length",
  // Types and conversions.
  R`typeof "@ud801"`, R`!!"@ud801"`, R`"@ud801" ? 1 : 2`, R`+"@ud801"`, R`Number("@ud801")`, R`"@ud801" * 1`, R`"@ud801" - 0`,
  R`"@ud801" == 0`, R`0 == "@ud801"`, R`NaN == "@ud801"`, R`"@ud801" == "@ud801"`, R`"@ud801" === "@ud801"`, R`"@ud801" === "@ud802"`,
  R`"@ud801" != "@ud801"`, R`"@ud801" !== "@ud801"`, R`"@ud801" == {toString() { return "@ud801"; }}`, R`({valueOf() { return "@udc00"; }}) == "@udc00"`,
  R`"@ud801" == true`, R`"@ud801" == null`, R`"@ud801" || 1`, R`"" || "@ud801"`, R`"@ud801" && 2`, R`null ?? "@ud801"`,
  R`String("@ud801")`, R`String("@ud801") === "@ud801"`, R`"@ud801".toString()`, R`"@ud801".valueOf()`, R`String.prototype.toString.call("@udc00")`,
  R`isNaN("@ud801")`, R`let r; switch ("@ud801") { case "@ud802": r = "no"; break; case "@ud801": r = "hit"; } r`,
  // Code units.
  R`String.fromCharCode(0xd801)`, R`String.fromCharCode(0xd83d, 0xde00) === "@u{1f600}"`, R`String.fromCharCode(0xd83d) + String.fromCharCode(0xde00)`,
  R`String.fromCharCode(0x1d801)`, R`String.fromCharCode(0xdc00, 0xd800, 0xdc00).length`, R`String.fromCharCode(0xd800).charCodeAt(0)`,
  // Concatenation: two halves make a pair.
  R`"@ud83d" + "@ude00"`, R`("@ud83d" + "@ude00").length`, R`("@ud83d" + "@ude00").codePointAt(0)`, R`"@ud83d" + "@ude00" === "@u{1f600}"`,
  R`"a" + "@ud801"`, R`"@ud801" + 1`, R`1 + "@ud801"`, R`"@ud801" + null`, R`"@ud801" + {}`, R`"@ud801" + [1, 2]`, R`"@ude00" + "@ud83d"`,
  R`let s = "@ud83d"; s += "@ude00"; s`, R`let s = ""; for (const u of [0xd83d, 0xde00, 0xd801]) s += String.fromCharCode(u); [s, s.length]`,
  R`function f(a, b) { return a + b; } [f("@ud83d", "@ude00"), f("a", "b"), f("@ud801", "c")]`,
  R`function f(a) { return a.length; } [f("@ud801"), f("ab")]`, R`function g(a, b) { return a < b; } [g("@ud801", "@ud802"), g("b", "a")]`,
  R`function h(s) { return s === "@ud801"; } [h("@ud801"), h("x")]`, R`function k(s) { return typeof s; } k("@udc00")`,
  R`function c(s) { return s + "@ude00"; } c("@ud83d") === "@u{1f600}"`, R`const a = ["@ud83d", "@ude00"]; a[0] + a[1]`,
  // Comparison by code units.
  R`"@ud801" < "@ud802"`, R`"@uffff" > "@ud83d@ude00"`, R`"@ud801" < "a"`, R`"@ud83d" < "@ud83d@ude00"`, R`"@ud83d@ude00" <= "@ud83d"`,
  R`"@udc00" > "@ud800"`, R`"@ud801" >= "@ud801"`, R`"z" < "@ud801"`, R`"@uffff" > "@ud801"`,
  // Indexing.
  R`"@ud83d@ude00"[0]`, R`"@ud83d@ude00"[1]`, R`"@ud83d@ude00"[2]`, R`"a@ud801"[1]`, R`"@ud801"[0] === "@ud801"`, R`"@ud83d@ude00"[0].length`,
  R`const s = "@ud83d@ude00"; s[0] + s[1] === s`, R`"@ud83d@ude00".charAt(0)`, R`"@ud83d@ude00".charAt(1).charCodeAt(0)`, R`"@ud83d@ude00".at(-1)`,
  R`"@ud83d@ude00".at(0) === "@ud83d"`, R`"@ud83d@ude00".charCodeAt(0)`, R`"@ud83d@ude00".charCodeAt(1)`, R`"@ud801".charCodeAt(0)`,
  R`"@ud83d@ude00".codePointAt(0)`, R`"@ud83d@ude00".codePointAt(1)`, R`"@ud801x".codePointAt(0)`, R`"@udc00".codePointAt(0)`,
  R`"@ud801@udc00".codePointAt(0)`, R`Object.keys("@ud83d@ude00")`, R`Object.entries("@ud83d@ude00")`, R`Object.values("a@udc00")`,
  R`"@ud83d@ude00".hasOwnProperty(1)`, R`"@ud801".hasOwnProperty(1)`, R`Object.getOwnPropertyNames("@ud801")`, R`({..."@ud83d@ude00"})`,
  R`const o = {..."a@udc00"}; [o[0], o[1]]`, R`let k = []; for (const i in "@ud801@udc00") k.push(i); k`,
  // Slicing between the halves of a pair.
  R`"@ud83d@ude00".slice(0, 1)`, R`"@ud83d@ude00".slice(1)`, R`"@ud83d@ude00".substring(1, 2)`, R`"@ud83d@ude00".substring(2, 1)`,
  R`"@ud83d@ude00".substr(0, 1)`, R`"@ud83d@ude00".substr(-1)`, R`"@ud83d@ude00".slice(0, 1) + "@ud83d@ude00".slice(1) === "@ud83d@ude00"`,
  R`"a@ud83d@ude00b".slice(1, 3)`, R`"a@ud83d@ude00b".slice(2, 4)`, R`"x@ud801y".slice(1, 2)`, R`"x@ud801y".slice(0, 1)`,
  R`"@ud801@ud83d@ude00".slice(1)`, R`"@ud801@ud83d@ude00".slice(0, 2)`,
  // Splitting.
  R`"@ud83d@ude00".split("")`, R`"a@ud801b".split("@ud801")`, R`"@ud83d@ude00x".split("@ude00")`, R`"a@ud801b".split("")`,
  R`"@ud83d@ude00@ud83d@ude00".split("@ud83d")`, R`"@ud83d@ude00".split("", 1)`, R`"@ud801".split()`, R`"a,@ud801".split(",")[1].length`,
  // Searching.
  R`"x@ud83d@ude00".indexOf("@ude00")`, R`"x@ud83d@ude00".indexOf("@ud83d")`, R`"@ud801a@ud801".lastIndexOf("@ud801")`, R`"@ud801a".indexOf("a")`,
  R`"@ud83d@ude00".includes("@ude00")`, R`"@ud83d@ude00".startsWith("@ud83d")`, R`"@ud83d@ude00".endsWith("@ude00")`, R`"@ud801".includes("@ud801")`,
  R`"@ud801b".startsWith("b", 1)`, R`"ab".indexOf("@ud801")`, R`"@ud83d@ude00".indexOf("@ud83d@ude00")`,
  // Padding, repeating, joining, trimming.
  R`"a".padStart(4, "@ud83d@ude00")`, R`"a".padEnd(4, "@ud83d@ude00")`, R`"@ud801".padStart(3)`, R`"@ud801".padEnd(2, "@udc00")`,
  R`"@ude00@ud83d".repeat(3)`, R`"@ude00@ud83d".repeat(3).length`, R`"@ud801".repeat(0)`, R`"@ud801".repeat(2)`,
  R`"@ud83d".concat("@ude00")`, R`"a".concat("@ud801", 1)`, R`"@ud801".concat()`, R`"@ud83d".concat("@ude00") === "@u{1f600}"`,
  R`" @ud801 ".trim()`, R`" @ud801 ".trimStart()`, R`" @ud801 ".trimEnd()`, R`"\t@ud801@udc00\n".trim()`, R`"@u00a0@ud801@u3000".trim().length`,
  // Well-formedness.
  R`"x@ud801".isWellFormed()`, R`"x".isWellFormed()`, R`"@ud83d@ude00".isWellFormed()`, R`"@ud83d@ude00".slice(1).isWellFormed()`,
  R`"x@ud801y".toWellFormed()`, R`"@udc00@ud800".toWellFormed()`, R`"@ud83d@ude00".toWellFormed() === "@ud83d@ude00"`, R`"ab".toWellFormed()`,
  R`"x@ud801y".toWellFormed().length`, R`"".isWellFormed()`,
  // Replacing with a string pattern.
  R`"a@ud801b".replace("@ud801", "-")`, R`"@ud83d@ude00".replace("@ude00", "x")`, R`"aXb".replace("X", "@ud801")`, R`"@ud801@ud801".replaceAll("@ud801", "@udc00")`,
  R`"@ud83d@ude00".replace("@ud83d", (m, i, s) => [m.length, i, s.length].join())`, R`"a@ud801".replace("a", "$'$'")`,
  // JSON.
  R`JSON.stringify("@ud801")`, R`JSON.stringify(["@ud83d", "@ud83d@ude00", "@udc00"])`, R`JSON.stringify({a: "@udfff"})`, R`JSON.stringify("@udfff@ud800").length`,
  R`JSON.parse('"\@ud801"') === "@ud801"`, R`JSON.parse('"\@ud83d\@ude00"')`, R`JSON.parse('["\@udc00"]')[0].length`, R`JSON.parse('"\@udc00\@ud800"')`,
  R`JSON.stringify(JSON.parse('"\@ud801"'))`, R`JSON.stringify({a: 1}, null, "@ud83d@ude00@ud83d@ude00@ud83d@ude00@ud83d@ude00@ud83d@ude00")`,
  R`JSON.stringify([1], null, "abcdefghijkl")`,
  // console.log: lone surrogates are written as U+FFFD, and escaped when inspected.
  R`console.log("@ud801")`, R`console.log("a@ud801b", 1)`, R`console.log(["@ud801", "a@udc00"])`, R`console.log({k: "@ud801"})`,
  R`console.log("%s", "@ud801")`, R`console.log("%j", "@ud801")`, R`console.log(new Map([["@ud801", "@udc00"]]))`, R`console.log(["@ud801'"])`,
  R`console.log(["@ud801'\""])`, R`console.log("x", "@ud801")`, R`console.log(new Set(["@ud83d", "@ud83d@ude00"]))`, R`console.log("%d", "@ud801")`,
  R`console.log("@ud801", "%s", 1)`, R`console.log([["@udc00"]])`, R`console.log(["@ud801\n"])`,
  // Map and Set keys.
  R`new Set(["@ud801", "@ud801", "@ud802"]).size`, R`new Map([["@ud83d", 1]]).get("@ud83d@ude00"[0])`, R`new Set(["@ud83d@ude00"]).has("@ud83d" + "@ude00")`,
  R`new Map([["@ud801", 1]]).get("@ud83d@ude00".slice(0, 1))`, R`const m = new Map(); m.set("@udc00", 1); m.set("@udc00", 2); [m.size, m.get("@udc00")]`,
  R`[...new Set("@ud83d@ude00".split(""))]`, R`new Set(["@ud801"]).has("@ud801")`, R`const m = new Map([["@ud801", 1]]); m.delete("@ud801"); m.size`,
  // Iteration by code points: a lone surrogate is one of its own.
  R`[..."@ud83d@ude00@ud801"]`, R`Array.from("a@udc00@ud83d@ude00")`, R`let n = []; for (const c of "a@ud801@ud83d@ude00@udc00") n.push(c.length); n`,
  R`[..."@ud801"].length`, R`const [a, b] = "@ud801@udc00x"; [a, b]`, R`const [a, b] = "@udc00@ud801"; [a, b]`, R`new Set("@ud801@ud801").size`,
  R`const it = "@ud801"[Symbol.iterator](); [it.next().value, it.next().done]`, R`Array.from("@ud83d@ude00".slice(1))`,
  // Arrays of such strings.
  R`["@ud801"]`, R`[1, "@ud801"].indexOf("@ud801")`, R`["@ud801"].includes("@ud801")`, R`["@udc00", "@ud800"].length`, R`({k: "@ud801"})`,
  R`["@ud801"].concat(["@udc00"]).length`, R`const a = ["b", "a"]; a.push("@ud801"); a.length`,
  // Strings thrown and caught.
  R`let r; try { throw "@ud801"; } catch (e) { r = e.length; } r`, R`let r; try { null.x; } catch (e) { r = e.message + "@ud801" === e.message + "@ud801"; } r`,
  // encodeURI and encodeURIComponent: a lone surrogate throws.
  R`encodeURIComponent("@ud801")`, R`encodeURIComponent("a@ud83d@ude00b")`, R`encodeURIComponent("@ude00")`, R`encodeURI("@ud83d")`,
  R`encodeURIComponent("@ud83d@ude00".slice(1))`, R`encodeURI("http://x/a b?c=d&e#f")`, R`encodeURIComponent("http://x/a b?c=d&e#f")`,
  R`encodeURIComponent("-_.!~*'()[];/?:@&=+$,#%")`, R`encodeURI("-_.!~*'()[];/?:@&=+$,#%")`, R`encodeURIComponent("@u00e9@u20ac@uffff")`,
  R`encodeURIComponent()`, R`encodeURIComponent(null)`, R`encodeURIComponent(12.5)`, R`encodeURIComponent({toString() { return "a b"; }})`,
  R`let r; try { encodeURIComponent("x@udc00"); } catch (e) { r = [e instanceof URIError, e.name, e.message]; } r`,
  R`encodeURIComponent.length`, R`encodeURI.name`, R`typeof encodeURIComponent`, R`encodeURIComponent("@ud83d" + "@ude00")`,
  // Regular expressions: matches holding half of a pair.
  R`new RegExp('.').exec('@ud83d@ude00')[0]`, R`'@ud83d@ude00'.replace(new RegExp('\@udc00|\@ude00'), 'x')`, R`'@ud83d@ude00'.split(new RegExp(''))`,
  R`'@ud83d@ude00'.match(new RegExp('.', 'g'))`, R`[...'@ud83d@ude00'.matchAll(new RegExp('.', 'g'))].map((m) => m[0])`,
  // More uses reviewed.
  R`["@ud801", "a", "@uffff", "@ud83d@ude00", "@udc00"].sort().map((s) => s.charCodeAt(0))`, R`["b", "@ud801", "a"].sort()`,
  R`Object.getOwnPropertyDescriptor("@ud83d@ude00", 0).value`, R`Object.getOwnPropertyDescriptor("@ud83d@ude00", 1).writable`,
  R`console.log("%o", "@ud801")`, R`console.log("%O", ["@ud801"])`, R`new Set("@ud801@ud801").has("@ud801")`, R`JSON.parse('[1, "\@ud801"]')[1].length`,
  // Joining arrays of such strings.
  R`["@ud801"].join()`, R`["@ud83d", "@ude00"].join("")`, R`["@ud83d", "@ude00"].join("") === "@u{1f600}"`, R`String(["@ud801", 1])`, R`"" + ["a", "@udc00"]`,
  R`["a", "b"].join("@ud801")`, R`[["@ud801"], "x"].join("-")`, R`"@ud83d@ude00".split("").reverse().join("")`, R`[1, "@ud801"] + ""`, R`+["@ud801"]`,
  R`[..."@ud83d@ude00@ud801"].join("|")`, R`Array.from("a@ud801").join()`, R`["@ud83d"].join("@ude00")`, R`[null, "@ud801", undefined].join("@udc00")`,
  R`const a = ["@ud83d"]; a.push("@ude00"); a.toString()`, R`({toString() { return ["@ud801"].join(); }}) + ""`,
  // Regular expressions made from strings with lone surrogates: without
  // `u`, code units; with `u`, a lone surrogate is a code point of its own.
  R`new RegExp("@ud801").test("@ud801")`, R`new RegExp("@ud801").test("@ud801@udc00")`, R`new RegExp("@ud801", "u").test("@ud801@udc00")`,
  R`new RegExp("@ud801", "u").test("@ud801")`, R`new RegExp("@udc00", "u").test("@ud801@udc00")`, R`new RegExp("@udc00").exec("@ud801@udc00").index`,
  R`new RegExp("[@ud800-@udbff]").exec("a@ud83d@ude00")[0]`, R`new RegExp("[@ud800-@udbff]").exec("a@ud83d@ude00").index`, R`new RegExp("[@ud800-@udbff]", "u").exec("a@ud83d@ude00")`,
  R`new RegExp("[@ud800-@udbff]", "u").exec("@ud83d@ude00@ud800")[0]`, R`new RegExp("[@ud800-@udbff]", "u").exec("@ud83d@ude00@ud800").index`,
  R`new RegExp("[@u2c00-@ud801]").test("@ud801")`, R`new RegExp("[@u2c00-@ud801]").test("@ud83d@ude00")`, R`new RegExp("[@u2c00-@ud801]").test("@ud801@udc00")`,
  R`new RegExp("[^@ud800-@udfff]").exec("@ud83d@ude00b")[0]`, R`"a@ud83d@ude00b".match(new RegExp("[@ud800-@udfff]", "g"))`,
  R`"a@ud83d@ude00b".match(new RegExp("[@ud800-@udfff]", "gu"))`, R`"a@ud83d@ude00b@udc00".match(new RegExp("[@ud800-@udfff]", "gu"))`,
  R`new RegExp("@ud83d").source`, R`new RegExp("a/@ud801\n").source`, R`new RegExp("@ud83d").toString()`,
  R`new RegExp("@ud801") instanceof RegExp`, R`RegExp("@ud801").source.length`, R`new RegExp(new RegExp("@ud801"), "g").source`, R`new RegExp("@ud801", "g").flags`,
  R`new RegExp(new RegExp("@ud801", "i")).test("@ud801")`, R`RegExp.prototype.toString.call({source: "@ud801", flags: "g"})`,
  R`const re = new RegExp("@udc00", "g"); re.exec("@ud83d@ude00x@udc00"); re.lastIndex`, R`const re = new RegExp("@udc00", "g"); [re.test("@udc00@udc00"), re.lastIndex, re.test("@udc00@udc00"), re.lastIndex]`,
  R`const re = new RegExp("@udc00", "uy"); re.lastIndex = 1; [re.test("@ud83d@udc00"), re.lastIndex]`, R`const re = new RegExp("@udc00", "y"); re.lastIndex = 1; [re.test("@ud83d@udc00"), re.lastIndex]`,
  R`const re = new RegExp(".", "gu"); re.lastIndex = 1; [re.exec("@ud83d@ude00")[0].length, re.lastIndex]`,
  R`"a@ud83d@ude00b".replace(new RegExp("[@ud800-@udfff]", "g"), "?")`, R`"a@ud83d@ude00b".replace(new RegExp("[@ud800-@udfff]", "gu"), "?")`,
  R`"@ud83d@ude00".split(new RegExp("@ude00"))`, R`"x@ud801y".search(new RegExp("@ud801"))`, R`"@ud801@ud801".match(new RegExp("@ud801", "g")).length`,
  R`[..."a@ud801b@ud801".matchAll(new RegExp("@ud801", "g"))].map((m) => m.index)`, R`[..."@ud801".matchAll(new RegExp("", "g"))].length`,
  R`[..."@ud83d@ude00".matchAll(new RegExp("", "gu"))].map((m) => m.index)`, R`[..."@ud83d@ude00".matchAll(new RegExp("", "g"))].map((m) => m.index)`,
  R`new RegExp("@ud801", "i").test("@ud801")`, R`new RegExp("(@ud801)").exec("x@ud801")[1]`, R`new RegExp("(@ud801)\\1").test("@ud801@ud801")`,
  R`new RegExp("@ud801+").exec("@ud801@ud801@ud801")[0].length`, R`"@ud801x".match(new RegExp(".", "g"))`, R`new RegExp(".", "u").exec("@ud801")[0]`,
  R`new RegExp("^.$", "u").test("@ud801")`, R`new RegExp("^.$", "u").test("@ud83d@ude00")`, R`new RegExp("^.$").test("@ud83d@ude00")`, R`new RegExp("[@ud801]", "u").test("@ud801@udc00")`,
  R`new RegExp("(?<g>@ud801)").exec("@ud801").groups.g`, R`"@ud801x".replace(new RegExp("(?<g>@ud801)"), "[$<g>]")`, R`"ab".replace(new RegExp("(?<x>a)"), "$<@ud801>")`,
  R`new RegExp("@ud801", "d").exec("x@ud801").indices[0]`, R`new RegExp("@ud801@udc00").test("@u{10400}")`, R`new RegExp("@ud801" + "@udc00").source === "@u{10400}"`,
  R`new RegExp("[" + "@ud83d" + "@ude00" + "]").exec("@ude00")[0]`, R`new RegExp("[" + "@ud83d" + "@ude00" + "]", "u").exec("@ude00@ud83d@ude00").index`,
  R`RegExp.escape("@ud801a")`, R`RegExp.escape("a@udc00b")`, R`RegExp.escape("@ud83d@ude00")`,
  R`"@ud801@ud802".replace(new RegExp("@ud801"), (m, i, s) => [m.length, i, s.length].join())`, R`"@ud801".replace(new RegExp("(@ud801)"), "$1$1")`,
  R`"x@ud801".replace(new RegExp("x"), "$'")`, R`"@ud801@udc00".replace(new RegExp("@ud801", "g"), "")`, R`"@udc00@ud801".replace(new RegExp("@udc00@ud801", "g"), "@ud801@udc00")`,
  // With `u`, V8 tries every code unit for the start of a match: nothing is
  // read from the middle of a pair, but an assertion or an empty match may
  // hold there; a `lastIndex` inside a pair starts at the pair, then sticky
  // inside it.
  R`/\B/u.exec("b@ud83d@ude00").index`, R`/(?=[\@udc00-\@udfff])/u.exec("@ud83d@ude00")`, R`/(?<=\@ud83d)/u.exec("@ud83d@ude00")`, R`/(?<=\@ud83d)/.exec("@ud83d@ude00").index`,
  R`"b@ud83d@ude00".split(/\B/u)`, R`"b@ud83d@ude00".split(/\B/)`, R`[..."b@ud83d@ude00".matchAll(/\B/gu)].map((m) => m.index)`, R`"b@ud83d@ude00".replace(/\B/gu, "|")`,
  R`"b@ud83d@ude00".search(/\B/u)`, R`[..."@ud83d@ude00a".matchAll(/a*/gu)].map((m) => m.index)`, R`[..."b@ud83d@ude00".matchAll(/(?<=b)\B|$/gu)].map((m) => m.index)`,
  R`const r = /\B/uy; r.lastIndex = 2; const m = r.exec("b@ud83d@ude00"); [m.index, r.lastIndex]`, R`/\B/ui.exec("b@ud83d@ude00").index`, R`/(?:)\B/u.exec("a@ud83d@ude00").index`,
  R`/(?=\@ude00)|\B/u.exec("@ud83d@ude00b").index`, R`/\B(?!\@ude00)/u.exec("b@ud83d@ude00").index`, R`/(?<!\@ud83d)\B/u.exec("b@ud83d@ude00").index`, R`/(?<=.)\B/u.exec("b@ud83d@ude00").index`,
  R`const r = /\B/gu; r.lastIndex = 2; const m = r.exec("b@ud83d@ude00"); [m.index, r.lastIndex]`, R`const r = /./uy; r.lastIndex = 2; [r.exec("b@ud83d@ude00")[0].length, r.lastIndex]`,
  R`const r = /\@ude00/uy; r.lastIndex = 2; [r.exec("b@ud83d@ude00"), r.lastIndex]`, R`const r = /(?:)/gu; r.lastIndex = 2; [r.exec("b@ud83d@ude00").index, r.lastIndex]`,
  R`/[^a]/u.exec("@udc00")[0]`, R`/(?<=@udc00)x/u.exec("@ud800@udc00x")`, R`/(?<=@udc00)x/u.exec("a@udc00x").index`, R`/[\@ud800-\@udfff]$/u.test("a@ud83d@ude00")`,
  // Literals written with escapes, on strings with lone surrogates.
  R`/\@ud801/.test("@ud801")`, R`/\@ud801/u.test("@ud801")`, R`/\@ud801/u.test("@ud801@udc00")`, R`/[\@ud800-\@udbff]/.exec("@ud83d@ude00")[0]`,
  R`/[\@ud83d\@ude00]/.exec("@ud83d@ude00")[0]`, R`/[\@ud83d\@ude00]/u.exec("@ud83d@ude00")[0]`, R`/^[^\@udc00-\@udfff]+$/.test("a@ud801")`,
  R`"@ud83d@ude00@ud801".replace(/[\@ud800-\@udbff](?![\@udc00-\@udfff])|(?<![\@ud800-\@udbff])[\@udc00-\@udfff]/g, "\@ufffd")`,
  R`"@ud83d@ude00".split(/(?:)/)`, R`"@ud83d@ude00".split(/(?:)/u)`, R`/\@udc00/.exec("@ud800@udc00").index`, R`/\@udc00/u.exec("@ud800@udc00")`,
  // YouTube: the bidi direction detection of the Closure Library.
  BIDI + R`texts.map((t) => rtlRe.test(t))`, BIDI + R`texts.map((t) => ltrRe.test(t))`, BIDI + R`texts.map((t) => ltrDirCheckRe.test(t))`,
  BIDI + R`texts.map((t) => rtlDirCheckRe.test(t))`, BIDI + R`texts.map((t) => ltrExitDirCheckRe.test(t))`, BIDI + R`texts.map((t) => rtlExitDirCheckRe.test(t))`,
  BIDI + R`texts.map(estimateDirection)`, BIDI + R`texts.map((t) => { const m = rtlRe.exec(t); return m === null ? -1 : m.index; })`,
  BIDI + R`texts.map((t) => t.replace(new RegExp("[" + rtlChars + "]", "g"), "R").replace(new RegExp("[" + ltrChars + "]", "g"), "L"))`,
  BIDI + R`[rtlRe.source.length, ltrRe.source.length, rtlRe.source === "[" + rtlChars + "]", ltrDirCheckRe.flags]`,
  BIDI + R`texts.map((t) => t.search(rtlRe))`, BIDI + R`texts.map((t) => (t.match(new RegExp("[" + ltrChars + "]", "g")) || []).length)`,
  BIDI + R`"a@ud83d@ude00b@ud802@udc00".split(new RegExp("[" + rtlChars + "]"))`,
  BIDI + R`[ltrChars.length, rtlChars.length, ltrChars.isWellFormed(), JSON.stringify(rtlChars).length, JSON.stringify(ltrChars).replace(new RegExp("[^ -~]", "g"), (c) => c.charCodeAt(0).toString(16) + ",")]`,
  // The same check as YouTube's main script writes it, in one literal.
  R`var PAH = RegExp("^[^A-Za-z@u00c0-@u00d6@u00d8-@u00f6@u00f8-@u02b8@u0300-@u0590@u0900-@u1fff@u200e@u2c00-@ud801@ud804-@ud839@ud83c-@udbff@uf900-@ufb1c@ufe00-@ufe6f@ufefd-@uffff]*[@u0591-@u06ef@u06fa-@u08ff@u200f@ud802-@ud803@ud83a-@ud83b@ufb1d-@ufdff@ufe70-@ufefc]");
["Hello", "@u05e9@u05dc@u05d5@u05dd", "123 @u0645", "@ud83d@ude00 @u05e9", "@ud802@udc00", "", "a@u05e9", "@u00e9t@u00e9", "@ud83a@udd00x", "@ud801@udc00@u05e9"].map((t) => PAH.test(t))`,
].map((source) => source.replace(/@u/g, "\\u"));
const render = v => Array.isArray(v) ? "[" + v.map(renderValue).join(", ") + "]"
  : "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
const renderFunction = f => f.name ? `[Function: ${f.name}]` : "[Function (anonymous)]";
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : typeof x === "function" ? renderFunction(x) : (x !== null && typeof x === "object" ? render(x) : String(x));
const show = v => typeof v === "string" ? JSON.stringify(v) : typeof v === "function" ? renderFunction(v) : (v !== null && typeof v === "object" ? render(v) : String(v));
const lines = [];
for (const source of cases) {
  if (!/^[\x20-\x7e\n]*$/.test(source)) throw new Error("a source is not ASCII: " + source);
  const logged = [];
  const log = (...args) => { logged.push("log\t" + util.format(...args).toWellFormed().replace(/(\n( *)at (?:[^\n()]* \([^\n()]*\)|[^\n ]*:\d+:\d+))+/g, (_, frame, indent) => "\n" + indent + "at <anonymous>")); };
  const context = vm.createContext({ console: { log } });
  const RealmError = vm.runInContext("Error", context);
  let result;
  let script;
  try { script = new vm.Script(source); }
  catch (e) { result = "error\tSyntax\t" + e.message; }
  if (script) {
    try { result = "ok\t" + show(script.runInContext(context)); }
    catch (e) {
      result = "error\tUncaught\t" + (e instanceof RealmError ? Error.prototype.toString.call(e) : String(e));
    }
  }
  const line = [...logged, result].join("\n");
  // A message with a lone surrogate cannot be compared: the engine refuses it.
  if (!line.isWellFormed()) throw new Error("a result with a lone surrogate: " + source);
  lines.push(JSON.stringify(source) + "\t" + JSON.stringify(line));
}
process.stdout.write(lines.join("\n") + "\n");
