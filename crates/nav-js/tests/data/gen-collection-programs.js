// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-collection-programs.js 300 > tests/data/collection-programs.tsv
// Random programs over a `Map` and a `Set`: `set`, `add`, `delete`, `get`,
// `has`, `clear`, and `forEach` loops whose callbacks change the
// collection they walk (adding, deleting ahead and behind, deleting then
// adding the current key, clearing, nesting another `forEach`), with runs
// of additions and deletions long enough to compact the entries while a
// loop is under way. Run by Node.js in a fresh realm each; columns as in
// tests/data/library.tsv. A larger count and a seed give more programs for
// `nav-js batch`:
//   node tests/data/gen-collection-programs.js 5000 7 batch /tmp/collections
//   cargo run -p nav-js --release -- batch /tmp/collections/programs.txt > /tmp/collections/actual.txt
//   diff /tmp/collections/actual.txt /tmp/collections/expected.txt
const fs = require("fs");
const util = require("util");
const vm = require("vm");
const count = Number(process.argv[2] || 300);
let seed = 0xc011_ec71_0a5e_ed5en ^ BigInt(process.argv[3] || 0);
const next = () => { seed ^= seed >> 12n; seed ^= (seed << 25n) & 0xffffffffffffffffn; seed ^= seed >> 27n; return (seed * 0x2545f4914f6cdd1dn) & 0xffffffffffffffffn; };
const below = n => Number(next() % BigInt(n));
const pick = items => items[below(items.length)];
// Keys that SameValueZero tells apart or not: `1` and `"1"`, `0` and `-0`,
// NaN, `null` and `undefined`, objects by identity.
const KEYS = ["0", "-0", "1", "2", "3", "4", "5", "6", "7", "\"1\"", "\"a\"", "\"b\"", "NaN", "null", "undefined", "true", "o1", "o2", "f1", "k", "k + 1"];
const VALUES = ["0", "-0", "1", "\"v\"", "null", "o1", "[k]", "v + 1", "{id: 9}"];
const C = () => pick(["m", "m", "s"]);
const action = (inside) => {
  const c = C();
  const key = pick(inside ? KEYS : KEYS.filter(k => !k.startsWith("k")));
  const val = pick(inside ? VALUES : VALUES.filter(v => !v.startsWith("v") && v !== "[k]"));
  // Inside a callback, what adds entries is bounded by the budget: an entry
  // added during a loop is visited, which could add another.
  const bounded = text => inside ? `if (budget-- > 0) { ${text} }` : text;
  switch (below(inside ? 13 : 9)) {
    case 0: case 1: return bounded(c === "m" ? `m.set(${key}, ${val});` : `s.add(${key});`);
    case 2: return `log.push(${c}.delete(${key}));`;
    case 3: return `log.push(show(m.get(${key})));`;
    case 4: return `log.push(${c}.has(${key}));`;
    case 5: return bounded(`for (let i = 0; i < ${8 + below(20)}; i++) ${c}.${c === "m" ? "set" : "add"}("t" + i${c === "m" ? ", i" : ""});`);
    case 6: return `for (let i = 0; i < ${8 + below(20)}; i++) ${c}.delete("t" + i);`;
    case 7: return below(4) === 0 ? `${c}.clear();` : `log.push(${c}.size);`;
    case 8: return `log.push(show(m.get("t" + ${below(10)})));`;
    // Only inside a callback, where `k` and `v` are the entry.
    case 9: return `if (budget-- > 0) { ${c}.delete(k); ${c === "m" ? "m.set(k, v)" : "s.add(k)"}; }`;
    case 10: return `if (budget-- > 0) ${c === "m" ? `m.set(${key}, ${val})` : `s.add(${key})`};`;
    case 11: return `${c}.delete(${key});`;
    default: return `if (budget-- > 0) ${c}.${c === "m" ? "set" : "add"}("n" + budget${c === "m" ? ", budget" : ""});`;
  }
};
const loop = (depth) => {
  const c = C();
  let body = `log.push(${c === "m" ? "\"<\" + show(k) + \"=\" + show(v)" : "\"<\" + show(k)"});`;
  const n = 1 + below(4);
  for (let j = 0; j < n; j++) {
    if (depth > 0 && below(4) === 0) body += " " + loop(depth - 1);
    else body += " " + action(true);
  }
  if (below(6) === 0) body += ` if (budget-- > 0 && ${c}.size > 3) { ${c}.clear(); }`;
  return `${c}.forEach((v, k) => { ${body} });`;
};
// At most three loops deep, so that every program stays far below the
// step limit of the engine.
const statement = () => below(3) === 0 ? loop(1) : action(false);
const programs = [], expected = [];
const lines = [];
for (let p = 0; p < count; p++) {
  let src = "let log = []; let budget = 40;\n"
    + "const o1 = {id: 1}; const o2 = {id: 2}; const f1 = () => 1;\n"
    + "function show(x) { return typeof x === \"object\" && x !== null ? (Array.isArray(x) ? \"[\" + x.map(show).join() + \"]\" : \"o\" + x.id) : typeof x === \"function\" ? \"f\" : 1 / x === -Infinity ? \"-0\" : String(x); }\n"
    + "function order(c) { let out = []; c.forEach((v, k) => out.push(c instanceof Map ? show(k) + \"=\" + show(v) : show(k))); return out.join(); }\n"
    + `let m = new Map([${Array.from({ length: below(6) }, () => `[${pick(KEYS.slice(0, 18))}, ${pick(VALUES.slice(0, 6))}]`).join(", ")}]);\n`
    + `let s = new Set([${Array.from({ length: below(6) }, () => pick(KEYS.slice(0, 18))).join(", ")}]);\n`;
  const n = 3 + below(6);
  for (let j = 0; j < n; j++) src += statement() + "\n";
  if (below(5) === 0) src += "console.log(m, s);\n";
  src += "log.map(show).join() + \"#\" + m.size + \":\" + order(m) + \"#\" + s.size + \":\" + order(s)";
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
