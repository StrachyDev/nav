// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-regexp-case.js > src/regexp/case_data.rs
// Generates the case-insensitive equivalence classes of regular
// expressions, as Node.js's V8 matches them:
//
// - without `u`, from the `Canonicalize` of ECMAScript (toUppercase with its
//   exceptions), computed with `String.prototype.toUpperCase`;
// - with `u`, found by matching every code point that has a case mapping
//   against every code point with `/x/giu`.
//
// Both are checked against V8's own matching, in full for code units
// without `u`, and with a backreference for every pair of each class with
// `u`. Any disagreement stops the script.
"use strict";

const hex = (n) => "0x" + n.toString(16).toUpperCase().padStart(4, "0");
const fail = (message) => { process.stderr.write(message + "\n"); process.exit(1); };

// Without `u`: classes of code units by Canonicalize.
const legacyCanon = new Uint32Array(65536);
for (let c = 0; c < 65536; c++) {
  const upper = String.fromCharCode(c).toUpperCase();
  if (upper.length !== 1) { legacyCanon[c] = c; continue; }
  const cu = upper.charCodeAt(0);
  legacyCanon[c] = c >= 128 && cu < 128 ? c : cu;
}
const legacyGroups = new Map();
for (let c = 0; c < 65536; c++) {
  const key = legacyCanon[c];
  if (!legacyGroups.has(key)) legacyGroups.set(key, []);
  legacyGroups.get(key).push(c);
}
// Check every code unit against V8: the units `/\uXXXX/gi` and
// `/[\uXXXX]/gi` find in a string of all units must be its class.
let all16 = "";
for (let c = 0; c < 65536; c++) all16 += String.fromCharCode(c);
const unitEscape = (c) => "\\u" + c.toString(16).padStart(4, "0");
const found = (re, text) => {
  const out = [];
  let m;
  while ((m = re.exec(text)) !== null) {
    out.push(m.index);
    if (m[0].length === 0) re.lastIndex++;
  }
  return out;
};
for (let c = 0; c < 65536; c++) {
  const expected = legacyGroups.get(legacyCanon[c]).join();
  for (const source of [unitEscape(c), "[" + unitEscape(c) + "]"]) {
    const actual = found(new RegExp(source, "gi"), all16).join();
    if (actual !== expected) fail(`legacy ${hex(c)} ${source}: V8 ${actual}, Canonicalize ${expected}`);
  }
}

// With `u`: classes of code points found by V8.
const cased = /[\p{Cased}\p{Changes_When_Casefolded}\p{Changes_When_Casemapped}\p{Case_Ignorable}]/u;
let allPoints = "";
const offsets = [];
for (let cp = 0; cp <= 0x10ffff; cp++) {
  if (cp >= 0xd800 && cp <= 0xdfff) continue;
  offsets.push(cp);
  allPoints += String.fromCodePoint(cp);
}
const byIndex = new Map();
{
  let index = 0;
  for (const cp of offsets) { byIndex.set(index, cp); index += cp > 0xffff ? 2 : 1; }
}
const parent = new Map();
const findRoot = (x) => { while (parent.has(x) && parent.get(x) !== x) x = parent.get(x); return x; };
const union = (a, b) => {
  if (!parent.has(a)) parent.set(a, a);
  if (!parent.has(b)) parent.set(b, b);
  const ra = findRoot(a), rb = findRoot(b);
  if (ra !== rb) parent.set(Math.max(ra, rb), Math.min(ra, rb));
};
const scanned = [];
for (const cp of offsets) {
  const s = String.fromCodePoint(cp);
  if (s.toUpperCase() === s && s.toLowerCase() === s && !cased.test(s)) continue;
  scanned.push(cp);
  const re = new RegExp("\\u{" + cp.toString(16) + "}", "giu");
  for (const index of found(re, allPoints)) union(cp, byIndex.get(index));
}
const unicodeGroups = new Map();
for (const cp of parent.keys()) {
  const root = findRoot(cp);
  if (!unicodeGroups.has(root)) unicodeGroups.set(root, []);
  unicodeGroups.get(root).push(cp);
}
// Every pair of a class must also match through a backreference and a
// class, and no code point outside the scanned ones may have a class.
for (const members of unicodeGroups.values()) {
  members.sort((a, b) => a - b);
  for (const a of members) {
    for (const b of members) {
      const sa = String.fromCodePoint(a), sb = String.fromCodePoint(b);
      if (!new RegExp("^(" + "\\u{" + a.toString(16) + "})\\1$", "ui").test(sa + sb)) fail(`backreference ${hex(a)} ${hex(b)}`);
      if (!new RegExp("^[\\u{" + a.toString(16) + "}]$", "ui").test(sb)) fail(`class ${hex(a)} ${hex(b)}`);
    }
  }
}
const scannedSet = new Set(scanned);
for (const cp of parent.keys()) if (!scannedSet.has(cp) && unicodeGroups.get(findRoot(cp)).length > 1 && !unicodeGroups.get(findRoot(cp)).some((x) => scannedSet.has(x))) fail(`unscanned ${hex(cp)}`);

const emit = (name, doc, groups, representative) => {
  const classes = [...groups.values()].filter((members) => members.length > 1).map((members) => {
    const sorted = [...members].sort((a, b) => a - b);
    const rep = representative(sorted);
    return [rep, ...sorted.filter((x) => x !== rep)];
  }).sort((a, b) => a[0] - b[0]);
  let text = doc.map((line) => "/// " + line + "\n").join("") + `#[rustfmt::skip]\npub(super) static ${name}: &[&[u32]] = &[\n`;
  let line = "   ";
  for (const members of classes) {
    const item = " &[" + members.map(hex).join(", ") + "],";
    if (line.length + item.length > 99) { text += line + "\n"; line = "   "; }
    line += item;
  }
  return text + line + "\n];\n";
};

let out = `// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Case-insensitive equivalence classes of regular expressions, generated
//! by \`tests/data/gen-regexp-case.js\` with Node.js ${process.version}
//! (Unicode ${process.versions.unicode}); do not edit.

`;
out += emit("LEGACY_CLASSES", [
  "The code units that match each other without `u`, by `Canonicalize`:",
  "the first of each class is the canonical form the others map to.",
], legacyGroups, (sorted) => legacyCanon[sorted[0]]);
out += "\n" + emit("UNICODE_CLASSES", [
  "The code points that match each other with `u`, by simple case",
  "folding: the first of each class is the smallest.",
], unicodeGroups, (sorted) => sorted[0]);
process.stdout.write(out);
process.stderr.write(`legacy classes: ${[...legacyGroups.values()].filter((g) => g.length > 1).length}, unicode classes: ${[...unicodeGroups.values()].filter((g) => g.length > 1).length}, scanned ${scanned.length}\n`);
