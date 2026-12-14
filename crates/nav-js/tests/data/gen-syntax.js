// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-syntax.js > tests/data/syntax.tsv
// Generates tests/data/syntax.tsv: programs using the operators and
// statements of step 4a, run by Node.js as scripts, in a fresh realm each.
// Columns as in tests/data/library.tsv. Syntax errors are reported as
// `error<TAB>Syntax<TAB>message`; only their kind is compared.
const util = require("util");
const vm = require("vm");
const cases = [
  // Unicode escapes in names.
  "var \\u0061b = 1; ab", "var a\\u{62} = 2; ab", "var \\u0030a", "({\\u0069d: 1}).id", "var o = {}; o.\\u0069d = 2; o.id", "var \\u{1F600}", "var \\u00", "var x\\u",
  "var a\\x41", "let \\u{0}", "let \\u{110000} = 1", "let \\u{61}\\u{62}\\u0063 = 3; abc", "let é\\u00e9 = 4; éé", "let a\\u200c = 5; a‌", "const \\u0024 = 6; $", "let _\\u005f = 7; __",
  "var a; \\u0061 = 8; a", "let \\u{0000000000062} = 10; b", "let x = 1; x\\u0020", "let \\uD83D = 1", "typeof \\u0075ndefined", "let \\u{00000061} = 9; a",
  // Equality.
  "1 == '1'", "null == undefined", "null == 0", "undefined == 0", "[] == false", "[1] == 1", "[1, 2] == '1,2'", "({}) == '[object Object]'",
  "NaN == NaN", "'' == 0", "'0' == false", "true == 1", "true == '1'", "'1' != 1", "null != false", "let o = {}; o == o", "let o = {}; o == {}",
  "let f = () => 1; f == '() => 1'", "0 == -0", "'a' == 'a'", "1 == true && 2 != true", "' \\n 1 \\t ' == 1", "'0x10' == 16", "Infinity == 'Infinity'",
  // Exponent and bitwise.
  "2 ** 10", "2 ** -1", "2 ** 3 ** 2", "(-2) ** 2", "(-8) ** (1 / 3)", "let a = 2; a **= 3; a", "1 ** Infinity", "NaN ** 0", "'3' ** '2'",
  "~5", "~-1", "~'7'", "~~3.7", "~~-3.7", "1 << 31", "1 << 32", "-1 >>> 0", "-16 >> 2", "-16 >>> 28", "5 & 3 | 8 ^ 1", "2 ** 31 | 0", "1.9 | 0", "(1e21) | 0",
  "NaN | 0", "Infinity & 1", "'12' & '10'", "null ^ undefined", "[5] << [1]", "let x = 5; x >>>= 1; x", "let x = 12; x &= 10; x |= 1; x ^= 3; x <<= 2; x >>= 1; x",
  "1 + 2 << 1", "1 << 2 + 1", "8 >> 1 > 3", "1 | 2 === 3", "(1 | 2) === 3", "5 & 1 === 1",
  // Nullish and logical assignment.
  "null ?? 'd'", "undefined ?? 0", "0 ?? 'd'", "'' ?? 'd'", "false ?? 1", "let a = null; let b; a ?? b ?? 3", "(null || 0) ?? 5", "null ?? (0 || 5)",
  "let x = null; x ??= 5; x", "let x = 0; x ??= 5; x", "let x = 0; x ||= 7; x", "let x = 1; x ||= 7; x", "let x = 1; x &&= 9; x", "let x = 0; x &&= 9; x",
  "let o = {}; o.a ??= 1; o.a ??= 2; o.a", "let o = {n: 0}; o.n ||= 4; o['n'] &&= 5; o.n", "let n = 0; let f = () => { n++; return 1; }; let x = 1; x ??= f(); x + n",
  "let o = {a: null}; let k = 'a'; o[k] ??= 'set'; o.a", "let f; f ??= () => 1; f.name",
  // Optional chaining.
  "let o = null; o?.a", "let o = {a: {b: 1}}; o?.a?.b", "let o = {}; o.a?.b", "let o = {}; o.a?.b.c.d", "let o = {a: [1, 2]}; o.a?.[1]", "let o; o?.[0]",
  "let o = {f() { return 7; }}; o.f?.()", "let o = {}; o.f?.()", "let o = null; o?.f()", "let f = null; f?.()", "let f = () => 3; f?.()",
  "let o = {f() { return this; }}; o?.f() === o", "let o = {a: {f() { return this.v; }, v: 9}}; o?.a.f()", "let o = {}; o?.m()", "let o = {a: {}}; o.a?.m()",
  "let f = 5; f?.()", "let o = {}; o?.a.b", "let n = 0; let o = null; o?.[n++]; n", "let n = 0; let o = {}; o?.[n++]; n", "let o = {a: 1}; typeof o?.b",
  "let o = {s: 'ab'}; o?.s.length", "let a = [[1]]; a?.[0]?.[0]", "let x = null; x?.y ?? 'fallback'",
  // Comma and void.
  "let i = 0; (i++, i++, i)", "let a = 1, b = 2; (a, b)", "void 0", "void 'x' === undefined", "let n = 0; void n++; n", "for (let i = 0, j = 10; i < j; i += 3, j -= 3) {} 'done'",
  "let r = []; for (let i = 0, j = 3; i < 3; i++, j--) r.push(i * j); r.join()",
  // Templates.
  "`a${1 + 1}b${'c'}`", "`${[1, 2]}|${null}|${undefined}|${{}}`", "`line1\nline2`.length", "`\\u0041\\n\\t`", "let x = 3; `x=${x}${`in${x}`}`", "``", "`$`", "`\\${x}`",
  "`${1}${2}${3}`", "let f = (s) => s.length; `${f('abc')}`", "`a${ { a: 1 }.a }b`", "`${'}'}`", "`${`${`deep`}`}`", "let o = {k: 'v'}; `${o.k}-${o['k']}`",
  "`${-0}`", "`${1e21}`", "`${() => 1}`", "`multi\r\nline`.length",
  // do-while.
  "let x = 0; do { x++ } while (x < 5) x", "let x = 10; do x++; while (x < 5); x", "let n = 0; do { n++; if (n === 2) continue; if (n === 4) break; } while (n < 10); n",
  "let s = ''; let i = 0; do s += i; while (++i < 3) s",
  // Labels.
  "let r = ''; outer: for (let i = 0; i < 3; i++) { for (let j = 0; j < 3; j++) { if (j === 1) continue outer; if (i === 2) break outer; r += i + '' + j; } } r",
  "let r = ''; block: { r += 'a'; break block; r += 'b'; } r", "let n = 0; a: b: while (true) { n++; if (n > 3) break a; continue b; } n",
  "let r = ''; l: { for (let i = 0; i < 5; i++) { if (i === 2) break l; r += i; } r += 'x'; } r", "let r = ''; l: if (true) { r += 1; break l; } r",
  "let c = 0; outer: do { c++; inner: while (true) { if (c < 3) continue outer; break outer; } } while (true); c",
  // switch.
  "function f(x) { switch (x) { case 1: return 'one'; case 2: case 3: return 'few'; default: return 'many'; } } f(1) + f(3) + f(9)",
  "let r = ''; switch (2) { case 1: r += '1'; case 2: r += '2'; case 3: r += '3'; break; case 4: r += '4'; } r",
  "let r = ''; switch (5) { default: r += 'd'; case 1: r += '1'; } r", "let r = ''; switch (1) { default: r += 'd'; case 1: r += '1'; } r",
  "let r = ''; switch ('1') { case 1: r = 'num'; break; case '1': r = 'str'; } r", "let r = 'none'; switch (NaN) { case NaN: r = 'nan'; } r",
  "let log = ''; let t = (v) => { log += v; return v; }; switch (3) { case t(1): case t(3): case t(5): } log", "switch (1) {} 'ok'",
  "let r = ''; for (let i = 0; i < 3; i++) { switch (i) { case 1: continue; default: r += i; } } r", "let x = 1; switch (x) { case 1: { let y = 2; x = y; } } x",
  "let fs = []; switch (1) { case 1: let v = 'case'; fs.push(() => v); } fs[0]()", "function g(k) { switch (typeof k) { case 'number': return k * 2; case 'string': return k + k; } } g(2) + g('a') + g(null)",
  "let r = 0; switch (true) { case r > 0: r = 'pos'; break; case r === 0: r = 'zero'; break; } r",
  // var.
  "function f() { return x; var x = 5; } f()", "var a = 1; var a; a", "function g() { var v = 1; { var v = 2; } return v; } g()",
  "let fs = []; for (var i = 0; i < 3; i++) fs.push(() => i); fs.map((f) => f()).join()", "var x = 1; { let y = 2; } x", "function h(p) { var p; return p; } h(4)",
  "function h(p) { var p = 9; return p; } h(4)", "var u; typeof u", "function f() { if (false) { var hidden = 1; } return hidden; } f()",
  "function f() { for (var k = 0; k < 2; k++) {} return k; } f()", "function f() { var g = () => q; var q = 'late'; return g(); } f()",
  "var s = 0; for (var i = 1; i <= 4; i++) s += i; s + i", "function f() { switch (1) { case 1: var w = 'w'; } return w; } f()",
  // Undeclared names.
  "typeof undeclared", "typeof undeclared === 'undefined'", "undeclared", "let f = () => missing; f()", "let f = () => missing; typeof f", "typeof missing.x",
  // in and delete.
  "'x' in {x: 1}", "'y' in {x: 1}", "0 in [1]", "1 in [1]", "'length' in []", "'push' in []", "'toString' in {}", "'toLocaleString' in {}", "'call' in (() => 1)",
  "'a' in 5", "'a' in null", "'max' in Math", "'keys' in Object", "let o = {a: 1}; delete o.a; 'a' in o", "let o = {a: 1}; delete o.b", "delete [].length",
  "'use strict'; delete [].length", "let s = 'ab'; delete s.length", "let s = 'ab'; delete s[5]", "let n = null; delete n.x", "let o = {a: 1, b: 2}; delete o['a']; Object.keys(o).join()",
  "let a = [1, 2, 3]; delete a[2]; a.length", "let o = {k: 1}; let r = delete o.k; r + '' + ('k' in o)", "delete Math.PI",
  // Lines, semicolons and comments.
  "let a = 1\nlet b = 2\na + b", "let a = 1\n;[1, 2].forEach((x) => { a += x })\na", "let x = 1 // one\n+ 2 /* two */\nx", "let s = 'a'\n+ 'b'\ns",
  "let f = () => 1\n;(f)()", "let r = 0\nfor (let i = 0; i < 3; i++)\n  r += i\nr", "let o = { a: 1, // first\n  b: 2 }\no.a + o.b", "let n = 1\nn\n++\nn",
  "let t = `a\nb`\nt.split('\\n').length", "let v = 5\nswitch (v) {\n  case 5:\n    v = 'five'\n    break\n  default:\n    v = 'other'\n}\nv",
  "let i = 0\ndo i++\nwhile (i < 3)\ni", "let a = [1,\n  2,\n  3,\n]\na.length", "let o = {f() {\n  return 'm'\n}}\no.f()", "let x = 1;; ;; x",
];
const render = v => Array.isArray(v) ? "[" + v.map(renderValue).join(", ") + "]"
  : "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
const renderFunction = f => f.name ? `[Function: ${f.name}]` : "[Function (anonymous)]";
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : typeof x === "function" ? renderFunction(x) : (x !== null && typeof x === "object" ? render(x) : String(x));
const show = v => typeof v === "string" ? JSON.stringify(v) : typeof v === "function" ? renderFunction(v) : (v !== null && typeof v === "object" ? render(v) : String(v));
const lines = [];
for (const source of cases) {
  const logged = [];
  const log = (...args) => { logged.push("log\t" + util.format(...args)); };
  let result;
  try { result = "ok\t" + show(new vm.Script(source).runInNewContext({ console: { log } })); }
  catch (e) {
    if (e instanceof Error || (e && /Error$/.test(e.constructor && e.constructor.name))) {
      result = e.constructor.name === "SyntaxError" ? "error\tSyntax\t" + e.message : "error\tUncaught\t" + e.constructor.name + ": " + e.message;
    } else result = "error\tUncaught\t" + String(e);
  }
  lines.push(JSON.stringify(source) + "\t" + JSON.stringify([...logged, result].join("\n")));
}
process.stdout.write(lines.join("\n") + "\n");
