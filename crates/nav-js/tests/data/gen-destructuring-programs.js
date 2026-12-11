// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-destructuring-programs.js 200 > tests/data/destructuring-programs.tsv
// Random programs that destructure, spread and loop with `for...of` and
// `for...in`, with defaults that log, run by Node.js in a fresh realm
// each. Columns as in tests/data/library.tsv. A caught error shows its
// type only: when a nested destructuring fails, V8 words its message after
// how its call printer reprints the source, which the hand-written cases of
// tests/data/gen-destructuring.js check for the common forms. A larger
// count and a seed
// give more programs for `nav-js batch`:
//   node tests/data/gen-destructuring-programs.js 3000 7 batch /tmp/destructuring
const fs = require("fs");
const vm = require("vm");
const count = Number(process.argv[2] || 200);
let seed = 0xde57_c0de_5ead_1234n ^ BigInt(process.argv[3] || 0);
const next = () => { seed ^= seed >> 12n; seed ^= (seed << 25n) & 0xffffffffffffffffn; seed ^= seed >> 27n; return (seed * 0x2545f4914f6cdd1dn) & 0xffffffffffffffffn; };
const below = n => Number(next() % BigInt(n));
const pick = items => items[below(items.length)];

let names = 0;
const fresh = () => "v" + names++;
const VALUES = ["1", "'s'", "null", "undefined", "[1, 2]", "[3, [4, 5]]", "{a: 1, b: 2}", "{a: {b: 6}}", "'xyz'", "[]", "{}", "[undefined, 7]", "{a: undefined, c: 8}"];
const DEFAULTS = () => pick(["0", "'d'", "(log.push('dflt'), 9)", "[10]", "{a: 'da'}"]);

// A pattern, and the names it binds.
const pattern = (depth, bound) => {
  const kind = depth > 0 ? below(4) : 0;
  if (kind <= 1) {
    const name = fresh();
    bound.push(name);
    return name;
  }
  if (kind === 2) {
    const parts = [];
    const n = 1 + below(3);
    for (let i = 0; i < n; i++) {
      if (below(5) === 0) { parts.push(""); continue; }
      let part = pattern(depth - 1, bound);
      if (below(3) === 0) part += " = " + DEFAULTS();
      parts.push(part);
    }
    if (below(4) === 0) { const rest = fresh(); bound.push(rest); parts.push("..." + rest); }
    return "[" + parts.join(", ") + "]";
  }
  const parts = [];
  const keys = ["a", "b", "c", "0", "length"];
  const n = 1 + below(2);
  for (let i = 0; i < n; i++) {
    const key = keys[(i + below(keys.length)) % keys.length];
    let part = key + ": " + pattern(depth - 1, bound);
    if (below(3) === 0) part += " = " + DEFAULTS();
    parts.push(part);
  }
  if (below(4) === 0) { const rest = fresh(); bound.push(rest); parts.push("..." + rest); }
  return "{" + parts.join(", ") + "}";
};

const statement = () => {
  const bound = [];
  switch (below(7)) {
    case 0: case 1: {
      const p = pattern(2, bound);
      return `{ let ${p} = ${pick(VALUES)}; out.push(${bound.map((n) => "JSON.stringify(" + n + ")").join(", ") || "'none'"}); }`;
    }
    case 2: {
      const p = pattern(2, bound);
      const defaulted = below(2) ? " = " + pick(VALUES) : "";
      return `{ const f = (${p}${defaulted}) => [${bound.join(", ")}].map((x) => JSON.stringify(x)).join('|'); out.push(f(${below(3) ? pick(VALUES) : ""})); }`;
    }
    case 3: {
      const p = pattern(1, bound);
      return `for (const ${p} of [${pick(VALUES)}, ${pick(VALUES)}]) out.push(${bound.map((n) => "JSON.stringify(" + n + ")").join(", ") || "'none'"});`;
    }
    case 4:
      return `out.push(JSON.stringify([...${pick(["[1, 2]", "'ab'", "[[3]]", "[]"])}, ...${pick(["[4]", "'c'", "[]"])}]), JSON.stringify({...${pick(VALUES)}, z: 1}));`;
    case 5:
      return `{ let keys = []; for (const k in ${pick(VALUES)}) keys.push(k); out.push(keys.join()); }`;
    default:
      return `out.push(Math.max(...${pick(["[1, 5]", "'123'", "[]", "[2, ...[9]]"])}), [${pick(["1", "'q'", "...[2, 3]"])}].length);`;
  }
};

const lines = [], programs = [], expected = [];
for (let k = 0; k < count; k++) {
  names = 0;
  let src = "let log = []; let out = [];\n";
  const n = 2 + below(4);
  for (let i = 0; i < n; i++) src += "try { " + statement() + " } catch (e) { out.push('E:' + e.name); }\n";
  src += "log.join() + '#' + out.join(' ')";
  let result;
  try { result = "ok\t" + JSON.stringify(new vm.Script(src).runInNewContext({})); }
  catch (e) { result = "error\tUncaught\t" + String(e); }
  if (process.argv[4] === "batch") { programs.push(src); expected.push(result); }
  else lines.push(JSON.stringify(src) + "\t" + JSON.stringify(result));
}
if (process.argv[4] === "batch") {
  fs.writeFileSync(process.argv[5] + "/programs.txt", programs.join("\n//---\n") + "\n");
  fs.writeFileSync(process.argv[5] + "/expected.txt", expected.join("\n") + "\n");
} else process.stdout.write(lines.join("\n") + "\n");
