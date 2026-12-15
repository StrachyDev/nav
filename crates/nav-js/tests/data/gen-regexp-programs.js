// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-regexp-programs.js > tests/data/regexp-programs.tsv
// or, for many more programs compared with `nav-js batch` (a seed may
// follow the count):
//   node tests/data/gen-regexp-programs.js /tmp/regexp 5000
//   cargo run -p nav-js --release -- batch /tmp/regexp/programs.txt > /tmp/regexp/actual.txt
//   diff /tmp/regexp/actual.txt /tmp/regexp/expected.txt
// Random patterns over a small alphabet chosen for case folding (`s`, `ſ`,
// `k`, the Kelvin sign, `ß`…), an astral character and line terminators,
// with random flags, run by `exec`, `replace`, `split`, `match` and
// `search` on random strings. Programs whose results would hold half of a
// surrogate pair, which gen-surrogate-programs.js covers, are left out,
// and so are the two kinds of patterns V8 handles differently from the
// standard, which the engine refuses: groups of the same name that can
// both match, and characters outside Latin-1 with Latin-1 case
// equivalents under `(?i:…)` without the `i` flag.
"use strict";
const fs = require("fs");
const util = require("util");
const vm = require("vm");

const dir = process.argv[2];
const count = Number(process.argv[3] || 400);
let seed = process.argv[4] ? BigInt(process.argv[4]) : dir ? 0x5eed_0f_2e9e_c0den : 0x0bad_c0de_2e9e_0f42n;
const next = () => { seed ^= seed >> 12n; seed ^= (seed << 25n) & 0xffffffffffffffffn; seed ^= seed >> 27n; return (seed * 0x2545f4914f6cdd1dn) & 0xffffffffffffffffn; };
const below = (n) => Number(next() % BigInt(n));
const pick = (items) => items[below(items.length)];
const chance = (percent) => below(100) < percent;

const CHARS = ["a", "b", "s", "S", "ſ", "k", "K", "K", "ß", "ẞ", "😀", "1", " ", "-", "\n"];
const LITERALS = ["a", "b", "s", "S", "ſ", "k", "K", "K", "ß", "ẞ", "😀", "1", " ", "-", "\\n", "\\-", "\\.", "\\x61",
  "\\u017f", "\\u212a", "\\cJ", "\\0", "\\uD83D\\uDE00", "\\u{1F600}", "\\ude00"];
const ESCAPES = ["\\d", "\\D", "\\w", "\\W", "\\s", "\\S", "."];
const CLASS_ITEMS = ["a", "b", "s", "S", "k", "K", "ſ", "\\u212a", "ß", "😀", "1", "-", "a-c", "A-Z", "j-l", "\\d", "\\w", "\\W", "\\s",
  "\\u017e-\\u0180", "\\u2100-\\u2130", "\\n", "\\b", "\\x00-\\x2f"];

let groups = 0;
let names = [];
// The disjunctions around the current point, each with its alternative,
// and where each named group is.
let path = [];
let disjunctions = 0;
let named = [];
const atom = (depth) => {
  const roll = below(100);
  if (roll < 30) return pick(LITERALS);
  if (roll < 40) return pick(ESCAPES);
  if (roll < 52) {
    let text = "[" + (chance(25) ? "^" : "");
    const items = 1 + below(3);
    for (let i = 0; i < items; i++) text += pick(CLASS_ITEMS);
    return text + "]";
  }
  if (roll < 58) return pick(["^", "$", "\\b", "\\B"]);
  if (roll < 64 && groups > 0) return chance(70) ? "\\" + (1 + below(groups)) : names.length > 0 ? "\\k<" + pick(names) + ">" : "\\1";
  if (depth <= 0) return pick(LITERALS);
  const kind = below(10);
  if (kind < 4) { groups++; return "(" + disjunction(depth - 1) + ")"; }
  if (kind < 5) {
    groups++;
    const name = pick(["x", "y", "z"]);
    if (!names.includes(name)) names.push(name);
    named.push([name, path.map((entry) => [...entry])]);
    return "(?<" + name + ">" + disjunction(depth - 1) + ")";
  }
  if (kind < 7) return "(?:" + disjunction(depth - 1) + ")";
  if (kind < 8) return "(?" + pick(["i", "-i", "m", "s", "i-s"]) + ":" + disjunction(depth - 1) + ")";
  return "(" + pick(["?=", "?!", "?<=", "?<!"]) + disjunction(depth - 1) + ")";
};
const quantifier = () => {
  const roll = below(100);
  const lazy = chance(30) ? "?" : "";
  if (roll < 60) return "";
  if (roll < 72) return "*" + lazy;
  if (roll < 82) return "+" + lazy;
  if (roll < 90) return "?" + lazy;
  if (roll < 95) return "{" + below(3) + "}" + lazy;
  return "{" + below(2) + "," + (chance(50) ? "" : 2 + below(2)) + "}" + lazy;
};
const alternative = (depth) => {
  let text = "";
  const terms = below(4);
  for (let i = 0; i < terms; i++) text += atom(depth) + quantifier();
  return text;
};
const disjunction = (depth) => {
  const entry = [disjunctions++, 0];
  path.push(entry);
  let text = alternative(depth);
  while (chance(20)) {
    entry[1]++;
    text += "|" + alternative(depth);
  }
  path.pop();
  return text;
};
// Whether two groups of the same name could both take part in a match,
// which the standard forbids.
const bothMatch = () => named.some(([name, first], i) => named.slice(i + 1).some(([other, second]) => {
  if (name !== other) return false;
  for (let k = 0; k < Math.min(first.length, second.length); k++) {
    if (first[k][0] !== second[k][0]) return true;
    if (first[k][1] !== second[k][1]) return false;
  }
  return true;
}));
const flags = () => {
  let text = "";
  for (const [flag, percent] of [["d", 10], ["g", 30], ["i", 40], ["m", 20], ["s", 20], ["u", 40], ["y", 10]]) {
    if (chance(percent)) text += flag;
  }
  return text;
};
const input = () => {
  let text = "";
  const length = below(9);
  for (let i = 0; i < length; i++) text += pick(CHARS);
  return text;
};

const program = () => {
  groups = 0;
  names = [];
  named = [];
  const pattern = disjunction(2);
  const inputs = [input(), input(), input()];
  const f = flags();
  let accepted = true;
  try { new RegExp(pattern, f); } catch { accepted = false; }
  if (accepted && bothMatch()) return null;
  if (!f.includes("i") && /\(\?i/.test(pattern) && /[ſ\u212a\u1e9e]|\\u017f|\\u212a/.test(pattern)) return null;
  return `let re = new RegExp(${JSON.stringify(pattern)}, ${JSON.stringify(f)});
let esc = (s) => s.replace(new RegExp("[^ -~]", "gu"), (c) => "\\\\u{" + c.codePointAt(0).toString(16) + "}");
let show = (m) => m === null ? "null" : m.index + ":" + m.map((x) => x === undefined ? "~" : x).join("|") + (m.groups === undefined ? "" : "#" + JSON.stringify(m.groups)) + (m.indices === undefined ? "" : "%" + JSON.stringify(m.indices) + JSON.stringify(m.indices.groups));
let inputs = ${JSON.stringify(inputs)};
let out = [];
for (let k = 0; k < inputs.length; k++) {
  let s = inputs[k];
  re.lastIndex = 0;
  out.push(show(re.exec(s)) + "@" + re.lastIndex);
  re.lastIndex = 0;
  out.push(s.replace(re, "<$&|$1|$\`|$<x>|$<q>>"));
  out.push(s.replace(re, (m) => "{" + m + "}"));
  out.push(s.split(re).map((x) => x === undefined ? "~" : x).join("|"));
  out.push(String(s.match(re)) + "@" + re.lastIndex + "@" + s.search(re));
}
esc(out.join(";"))`;
};

const render = v => Array.isArray(v) ? "[" + v.map(renderValue).join(", ") + "]"
  : "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : (x !== null && typeof x === "object" ? render(x) : String(x));
const show = v => typeof v === "string" ? JSON.stringify(v) : (v !== null && typeof v === "object" ? render(v) : String(v));

// The result of `source`, or `null` when a string it makes holds half of a
// surrogate pair.
const run = (source) => {
  const context = vm.createContext({});
  const RealmError = vm.runInContext("Error", context);
  // The same program without escaping tells whether its strings are whole.
  const raw = source.replace(/esc\(out\.join\(";"\)\)$/, 'out.join(";")');
  try {
    const whole = new vm.Script(raw).runInContext(vm.createContext({}));
    if (!whole.isWellFormed()) return null;
    return "ok\t" + show(new vm.Script(source).runInContext(context));
  } catch (e) {
    return "error\tUncaught\t" + (e instanceof RealmError ? Error.prototype.toString.call(e) : String(e));
  }
};

const programs = [];
const expected = [];
let skipped = 0;
while (programs.length < count) {
  const source = program();
  if (source === null) { skipped++; continue; }
  const result = run(source);
  if (result === null) { skipped++; continue; }
  programs.push(source);
  expected.push(result);
}
if (dir) {
  fs.writeFileSync(dir + "/programs.txt", programs.join("\n//---\n") + "\n");
  fs.writeFileSync(dir + "/expected.txt", expected.join("\n") + "\n");
} else {
  process.stdout.write(programs.map((source, i) => JSON.stringify(source) + "\t" + JSON.stringify(expected[i])).join("\n") + "\n");
}
process.stderr.write(`${programs.length} programs, ${skipped} left out\n`);
