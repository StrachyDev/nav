// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory, then compare with `nav-js batch`:
//   node tests/data/gen-syntax-programs.js /tmp/syntax 2000
//   cargo run -p nav-js --release -- batch /tmp/syntax/programs.txt > /tmp/syntax/actual.txt
//   diff /tmp/syntax/actual.txt /tmp/syntax/expected.txt
// Random programs over the operators and statements of step 4a, laid out
// with and without semicolons, over lines, with comments. The grammar is
// the one of `random_syntax_programs_agree_three_ways` in tests/syntax.rs.
const fs = require("fs");
const util = require("util");
const vm = require("vm");
const dir = process.argv[2];
const count = Number(process.argv[3] || 2000);
let seed = 0x0bad_5eed_1234_5678n;
const next = () => { seed ^= seed >> 12n; seed ^= (seed << 25n) & 0xffffffffffffffffn; seed ^= seed >> 27n; return (seed * 0x2545f4914f6cdd1dn) & 0xffffffffffffffffn; };
const below = n => Number(next() % BigInt(n));
const pick = items => items[below(items.length)];
const LEAVES = ["0", "1", "(-1)", "2.5", "7", "\"\"", "\"a\"", "\"3\"", "null", "undefined", "true", "false", "a", "b", "n", "o.p", "o?.q", "o.r?.s", "arr?.[1]", "arr.length", "[2]", "NaN"];
const BINARY = ["==", "!=", "===", "!==", "**", "&", "|", "^", "<<", ">>", ">>>", "??", "+", "-", "*", "%", "<", ">=", "&&", "||"];
const expr = (d) => {
  if (d === 0 || below(3) === 0) return pick(LEAVES);
  switch (below(7)) {
    case 0: return pick(["~", "!", "-", "typeof ", "void "]) + "(" + expr(d - 1) + ")";
    case 1: return "`" + pick(["", "t", "x="]) + "${" + expr(d - 1) + "}" + pick(["", "|", "!"]) + "`";
    case 2: return "(" + expr(d - 1) + ", " + expr(d - 1) + ")";
    case 3: return "(" + expr(d - 1) + " ? " + expr(d - 1) + " : " + expr(d - 1) + ")";
    default: return "(" + expr(d - 1) + " " + pick(BINARY) + " " + expr(d - 1) + ")";
  }
};
let vars = 0;
const stmt = () => {
  const e = () => expr(2);
  switch (below(12)) {
    case 0: return `a = ${e()}`;
    case 1: return `b ${pick(["??=", "||=", "&&="])} ${e()}`;
    case 2: return `var v${vars++} = ${e()}`;
    case 3: return `switch (${e()}) { case ${pick(LEAVES)}: log += "x"; case ${pick(LEAVES)}: log += "y"; break; default: log += "z" }`;
    case 4: return `lbl: for (let i = 0; i < 3; i++) { if (${e()}) continue lbl; if (${e()}) break lbl; log += i }`;
    case 5: return `do { n++; log += n } while (n < 3 && ${e()})`;
    case 6: return `o.p = ${e()}`;
    case 7: return `delete o.${pick(["p", "q", "r"])}`;
    case 8: return `log += \`\${${e()}}|\``;
    case 9: return `n ${pick(["+=", "**=", "|=", "<<=", ">>>=", "^="])} ${pick(["1", "2", "(-1)", "\"3\""])}`;
    case 10: return `blk: { if (${e()}) break blk; log += "k" }`;
    default: return `o.q ??= ${e()}`;
  }
};
const SEPARATORS = [";\n", "\n", "; ", ";\n// comment\n", " /* c */;\n", "\n\n  "];
const render = v => Array.isArray(v) ? "[" + v.map(renderValue).join(", ") + "]"
  : "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : (x !== null && typeof x === "object" ? render(x) : String(x));
const show = v => typeof v === "string" ? JSON.stringify(v) : (v !== null && typeof v === "object" ? render(v) : String(v));
const programs = [], expected = [];
for (let k = 0; k < count; k++) {
  vars = 0;
  let src = "let a = 1, b = null, n = 0, log = \"\"\nlet o = {p: 1, r: {s: 2}}\nlet arr = [3, 4]\n";
  for (let j = 0; j < 7; j++) src += stmt() + pick(SEPARATORS);
  src += "log + \"#\" + a + \"#\" + b + \"#\" + n + \"#\" + o.p + \"#\" + o.q";
  programs.push(src);
  let result;
  try { result = "ok\t" + show(new vm.Script(src).runInNewContext({})); }
  catch (e) { result = e.constructor.name === "SyntaxError" ? "error\tSyntax\t" + e.message : "error\tUncaught\t" + e.constructor.name + ": " + e.message; }
  expected.push(result);
}
fs.writeFileSync(dir + "/programs.txt", programs.join("\n//---\n") + "\n");
fs.writeFileSync(dir + "/expected.txt", expected.join("\n") + "\n");
