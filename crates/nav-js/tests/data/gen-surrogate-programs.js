// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-surrogate-programs.js > tests/data/surrogate-programs.tsv
// or, for many more programs compared with `nav-js batch` (a seed may
// follow the count):
//   node tests/data/gen-surrogate-programs.js /tmp/surrogates 5000
//   cargo run -p nav-js --release -- batch /tmp/surrogates/programs.txt > /tmp/surrogates/actual.txt
//   diff /tmp/surrogates/actual.txt /tmp/surrogates/expected.txt
// Random patterns over halves of surrogate pairs, whole pairs and a few
// letters, written as escapes or as the code units themselves (a pattern
// made from a string, as `RegExp("[" + ranges + "]")`), with random flags,
// run by `exec`, `replace`, `split`, `match` and `search` on random
// strings holding lone surrogates and pairs: the harness of
// gen-regexp-programs.js. Left out: a pattern with a lone surrogate that
// V8 rejects, whose message the engine refuses to show, and the two kinds
// of patterns that file leaves out. Every `\u` of this file is written
// `@u`, so that no tool on the way reads the escapes as characters.
"use strict";
const fs = require("fs");
const vm = require("vm");

const U = (text) => text.replace(/@u/g, "\\u");
// A string of the code units written `@uxxxx`.
const unit = (text) => JSON.parse('"' + U(text) + '"');

const dir = process.argv[2];
const count = Number(process.argv[3] || 400);
let seed = process.argv[4] ? BigInt(process.argv[4]) : dir ? 0x5eed_5a11_d0c0_0001n : 0x0bad_5a11_d0c0_0002n;
const next = () => { seed ^= seed >> 12n; seed ^= (seed << 25n) & 0xffffffffffffffffn; seed ^= seed >> 27n; return (seed * 0x2545f4914f6cdd1dn) & 0xffffffffffffffffn; };
const below = (n) => Number(next() % BigInt(n));
const pick = (items) => items[below(items.length)];
const chance = (percent) => below(100) < percent;

const HALVES = ["@ud801", "@udc00", "@ud83d", "@ude00", "@ud800", "@udfff"].map(unit);
const CHARS = ["a", "b", "-", " ", ...HALVES, unit("@ud83d@ude00"), unit("@ud801@udc00"), unit("@ud800@udc00")];
const LITERALS = ["a", "b", "-", ...HALVES, ...["@ud801", "@udc00", "@ud83d", "@ude00", "@ud83d@ude00", "@u{1F600}", "@u{10400}", "@ud801@udc00"].map(U)];
const ESCAPES = ["\\w", "\\W", "\\s", "\\S", "."];
const CLASS_ITEMS = ["a", "b", "-", ...HALVES,
  ...["@ud800-@udbff", "@udc00-@udfff", "@u2c00-@ud801", "@ud804-@ud839", "@ud83c-@udbff", "@ud83d@ude00"].map(unit),
  ...["@ud800-@udbff", "@udc00-@udfff", "@ud801", "@ude00", "@ud83d@ude00", "@u{1F600}"].map(U),
  "a-z", "\\w", "\\W"];

let groups = 0;
let names = [];
let path = [];
let disjunctions = 0;
let named = [];
const atom = (depth) => {
  const roll = below(100);
  if (roll < 36) return pick(LITERALS);
  if (roll < 44) return pick(ESCAPES);
  if (roll < 64) {
    let text = "[" + (chance(25) ? "^" : "");
    const items = 1 + below(3);
    for (let i = 0; i < items; i++) text += pick(CLASS_ITEMS);
    return text + "]";
  }
  if (roll < 68) return pick(["^", "$", "\\b", "\\B"]);
  if (roll < 74 && groups > 0) return chance(70) ? "\\" + (1 + below(groups)) : names.length > 0 ? "\\k<" + pick(names) + ">" : "\\1";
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
  for (const [flag, percent] of [["d", 10], ["g", 30], ["i", 30], ["m", 10], ["s", 20], ["u", 50], ["y", 10]]) {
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
  if (!accepted && !pattern.isWellFormed()) return null;
  if (accepted && bothMatch()) return null;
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

const show = (v) => typeof v === "string" ? JSON.stringify(v) : String(v);
const run = (source) => {
  const context = vm.createContext({});
  const RealmError = vm.runInContext("Error", context);
  try {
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
  if (!result.isWellFormed()) { skipped++; continue; }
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
