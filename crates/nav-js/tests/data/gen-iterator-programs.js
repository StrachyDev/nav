// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-iterator-programs.js 300 > tests/data/iterator-programs.tsv
// Random programs over a `Map`, a `Set` and an array and the iterators of
// all three: `keys()`, `values()` and `entries()` stepped by `next()`,
// walked by `for...of` loops that break early, spread, destructured and
// copied, while the collections gain and lose entries, are cleared, and
// compact under long runs of deletions; and `matchAll` over random
// strings. Run by Node.js in a fresh realm each; columns as in
// tests/data/library.tsv. A larger count and a seed give more programs for
// `nav-js batch`:
//   node tests/data/gen-iterator-programs.js 5000 7 batch /tmp/iterators
//   cargo run -p nav-js --release -- batch /tmp/iterators/programs.txt > /tmp/iterators/actual.txt
//   diff /tmp/iterators/actual.txt /tmp/iterators/expected.txt
const fs = require("fs");
const util = require("util");
const vm = require("vm");
const count = Number(process.argv[2] || 300);
let seed = 0x17e2_a7c0_5eed_0001n ^ BigInt(process.argv[3] || 0);
const next = () => { seed ^= seed >> 12n; seed ^= (seed << 25n) & 0xffffffffffffffffn; seed ^= seed >> 27n; return (seed * 0x2545f4914f6cdd1dn) & 0xffffffffffffffffn; };
const below = n => Number(next() % BigInt(n));
const pick = items => items[below(items.length)];
const KEYS = ["0", "1", "2", "3", "4", "5", "\"a\"", "\"b\"", "NaN", "-0", "null", "o1"];
const VALUES = ["0", "1", "\"v\"", "null", "o1", "[1]"];
const ITERATORS = ["i1", "i2", "i3"];
const STRINGS = ["\"a1b22c333\"", "\"aaa\"", "\"\"", "\"x-y-z\"", "\"😀a😀\"", "\"Ab aB\""];
const PATTERNS = ["/\\d+/g", "/a*?/g", "/(?:)/gu", "/(?<l>[a-z])/g", "/a/gy", "/[^-]/gu", "/./gu", "/b/gi"];
const C = () => pick(["m", "s", "a"]);
const make = () => {
  const c = C();
  return `${c}.${pick(c === "a" ? ["keys", "values", "entries"] : c === "m" ? ["keys", "values", "entries"] : ["values", "keys", "entries"])}()`;
};
// Changes to the collections; inside a loop, what adds is bounded by the
// budget, since an entry added during a loop is visited.
const change = (inside) => {
  const bounded = text => inside ? `if (budget-- > 0) { ${text} }` : text;
  const key = pick(KEYS);
  switch (below(12)) {
    case 0: return bounded(`m.set(${key}, ${pick(VALUES)});`);
    case 1: return bounded(`s.add(${key});`);
    case 2: return bounded(`a.push(${key});`);
    case 3: return `log.push(m.delete(${key}));`;
    case 4: return `log.push(s.delete(${key}));`;
    case 5: return `log.push(show(a.pop()));`;
    case 6: return `log.push(show(a.shift()));`;
    case 7: return `a.splice(${below(3)}, ${below(3)});`;
    case 8: return below(3) === 0 ? `${pick(["m", "s"])}.clear();` : `log.push(m.size + s.size + a.length);`;
    case 9: return bounded(`for (let j = 0; j < ${10 + below(30)}; j++) ${pick(["m.set(\"t\" + j, j)", "s.add(\"t\" + j)"])};`);
    case 10: return `for (let j = 0; j < ${10 + below(30)}; j++) { m.delete("t" + j); s.delete("t" + j); }`;
    default: return bounded(`${pick(["m.set(\"n\" + budget, budget)", "s.add(\"n\" + budget)", "a.push(budget)"])};`);
  }
};
const use = (depth) => {
  const it = pick(ITERATORS);
  switch (below(depth > 0 ? 13 : 11)) {
    case 0: case 1: return `${it} = ${make()};`;
    case 2: case 3: return `log.push(show(${it}.next()));`;
    case 4: return `log.push(show([...${it}]));`;
    case 5: return `{ const [x, y] = ${it}; log.push(show(x), show(y)); }`;
    case 6: return `{ const [x = "d", , z] = ${it}; log.push(show(x), show(z)); }`;
    case 7: return `{ let x, y; [x, ...y] = ${it}; log.push(show(x), show(y)); }`;
    case 8: return `log.push(show(Array.from(${it}, (v, i) => i < 3 ? v : ${it}.next().done)));`;
    case 9: return below(2) ? `log.push(new Set(${it}).size);` : `log.push(show(Object.fromEntries(${pick(["m.entries()", "[...m].values()", "a.entries()"])})));`;
    case 10: return `log.push(show([...${pick(STRINGS)}.matchAll(${pick(PATTERNS)})].map((r) => r[0] + r.index)));`;
    default: return loop(depth - 1);
  }
};
const loop = (depth) => {
  const over = below(3) === 0 ? C() : pick(ITERATORS);
  let body = "log.push(\"<\" + show(v));";
  const n = 1 + below(3);
  for (let j = 0; j < n; j++) body += " " + (below(2) ? change(true) : use(depth));
  if (below(3) === 0) body += ` if (budget-- < ${below(40)}) break;`;
  if (below(4) === 0) body += ` if (budget % 3 === 0) continue;`;
  return `for (const v of ${over}) { if (budget-- < 0) break; ${body} }`;
};
const statement = () => below(4) === 0 ? loop(1) : below(2) ? use(1) : change(false);
const programs = [], expected = [];
const lines = [];
for (let p = 0; p < count; p++) {
  let src = "let log = []; let budget = 60; const o1 = {id: 1};\n"
    + "function show(x) { return typeof x === \"object\" && x !== null ? (Array.isArray(x) ? \"[\" + x.map(show).join() + \"]\" : \"value\" in x ? \"{\" + show(x.value) + (x.done ? \"!\" : \"\") + \"}\" : x.id ? \"o\" + x.id : JSON.stringify(x)) : 1 / x === -Infinity ? \"-0\" : String(x); }\n"
    + `let m = new Map([${Array.from({ length: below(6) }, () => `[${pick(KEYS)}, ${pick(VALUES)}]`).join(", ")}]);\n`
    + `let s = new Set([${Array.from({ length: below(6) }, () => pick(KEYS)).join(", ")}]);\n`
    + `let a = [${Array.from({ length: below(6) }, () => pick(KEYS)).join(", ")}];\n`
    + `let i1 = ${make()}, i2 = ${make()}, i3 = ${make()};\n`;
  const n = 4 + below(8);
  for (let j = 0; j < n; j++) src += statement() + "\n";
  if (below(6) === 0) src += `console.log(${pick(ITERATORS)}, ${pick(["m.keys()", "s.entries()", "m.entries()", "s.values()"])});\n`;
  src += "log.join()";
  const logged = [];
  const log = (...args) => { logged.push("log\t" + util.format(...args)); };
  let result;
  try { result = "ok\t" + JSON.stringify(new vm.Script(src).runInNewContext({ console: { log } })); }
  catch (e) { result = "error\tUncaught\t" + String(e); }
  result = [...logged, result].join("\n");
  if (process.argv[4] === "batch") { programs.push(src); expected.push(result); }
  else lines.push(JSON.stringify(src) + "\t" + JSON.stringify(result));
}
if (process.argv[4] === "batch") {
  fs.writeFileSync(process.argv[5] + "/programs.txt", programs.join("\n//---\n") + "\n");
  fs.writeFileSync(process.argv[5] + "/expected.txt", expected.join("\n") + "\n");
} else process.stdout.write(lines.join("\n") + "\n");
