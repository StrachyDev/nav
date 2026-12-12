// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-iteration.js > tests/data/iteration.tsv
// Generates tests/data/iteration.tsv: `for...of`, spread, `Array.from` and
// destructuring over maps, sets, arrays and strings, while they change,
// and loops left early, run by Node.js with the harness of
// tests/data/gen-collections.js.
const util = require("util");
const vm = require("vm");

const cases = [
  // Maps and sets.
  "let out = []; for (const x of new Set([1, 2, 3])) out.push(x); out", "let out = []; for (const e of new Map([[1, 'a'], [2, 'b']])) out.push(e); out",
  "let out = []; for (const [k, v] of new Map([['a', 1], ['b', 2]])) out.push(k + v); out", "[...new Set([3, 1, 3, 2])]", "[...new Map([[1, 2], [3, 4]])]",
  "Array.from(new Set(['x', 'y']))", "Array.from(new Map([[1, 'one']]))", "Array.from(new Set([1, 2, 3]), (x, i) => x * 10 + i)", "Array.from(new Map([[1, 2]]), ([k, v]) => k + v)",
  "Math.max(...new Set([4, 9, 2]))", "const [a, b] = new Set(['first', 'second']); a + b", "const [[k, v]] = new Map([['key', 'value']]); k + v", "const [first, ...rest] = new Set([1, 2, 3]); rest",
  "let s = new Set([1, 2]); let out = []; for (const x of s) { out.push(x); if (x < 5) s.add(x + 2); } out", "let s = new Set([1, 2, 3, 4]); let out = []; for (const x of s) { out.push(x); s.delete(x + 1); } out",
  "let s = new Set([1, 2, 3]); let out = []; for (const x of s) { out.push(x); s.clear(); } out", "let s = new Set([1, 2, 3]); let out = []; for (const x of s) { out.push(x); if (x === 1) { s.clear(); s.add(9); } } out",
  "let m = new Map([[1, 1]]); let n = 0; for (const [k] of m) { m.delete(k); if (++n < 5) m.set(k + 1, 0); } [n, [...m].length]",
  "let s = new Set(); for (let i = 0; i < 40; i++) s.add(i); let out = []; for (const x of s) { if (x < 30) s.delete(x + 1); out.push(x); } out.length",
  "let s = new Set([1, 2, 3]); let out = []; for (const x of s) { if (x === 2) break; out.push(x); } s.add(4); for (const x of s) out.push(x); out",
  "let s = new Set([1, 2, 3]); function f() { for (const x of s) if (x === 2) return x; } [f(), f(), [...s]]",
  "let s = new Set([1, 2, 3]); let out = []; try { for (const x of s) { out.push(x); throw 'stop'; } } catch (e) { out.push(e); } for (const x of s) out.push(x); out",
  "let s = new Set(['a', 'b']); let out = []; for (const x of s) for (const y of s) out.push(x + y); out", "let s = new Set([1, 2, 3]); let out = []; outer: for (const x of s) { for (const y of s) { if (y === 2) continue outer; out.push(x + '' + y); } } out",
  "let m = new Map([[1, 'a']]); let fs = []; for (const [k, v] of m) fs.push(() => k + v); m.set(2, 'b'); fs.map((f) => f())", "let fs = []; for (const x of new Set([1, 2, 3])) fs.push(() => x); fs.map((f) => f())",
  "let s = new Set([1]); for (const x of s) { x = 2; }", "let s = new Set([5]); let x; for (x of s); x", "let o = {}; for (o.p of new Set(['v'])); o.p", "let a = []; for (a[a.length] of new Set([1, 2])); a",
  "let out = []; for (const x of new Set([1, 2])) { let y = x * 2; out.push(y); } out", "for (const x of new Map()) throw 'never'; 'empty'", "let n = 0; for (const x of new Set([undefined, null, NaN, NaN, 0, -0])) n++; n",
  "let s = new Set([1, 2]); s.foo = 1; [...s]", "let m = new Map([[{}, 1]]); for (const [k] of m) k.p = 1; [...m][0][0].p",
  "let m = new Map([['x', 1]]); [...m].map(([k, v]) => k + v)", "new Set([...new Set([1, 2]), ...new Set([2, 3])]).size", "new Map([...new Map([[1, 'a']]), [2, 'b']]).get(2)",
  "let s = new Set([1, 2, 3]); let total = 0; for (const x of s) total += x; for (const x of s) total += x; total",
  // Arrays and strings, live.
  "let a = [1, 2]; let out = []; for (const x of a) { out.push(x); if (a.length < 5) a.push(x + 10); } out", "let a = [1, 2, 3, 4]; let out = []; for (const x of a) { out.push(x); a.pop(); } out",
  "let a = [1, 2, 3]; let out = []; for (const x of a) { out.push(x); a.shift(); } out", "let out = []; for (const c of 'a😀b') out.push(c); out",
  "let a = [1, 2, 3]; let out = []; for (const x of a) { if (x === 2) break; out.push(x); } out",
  "let a = [1, 2, 3]; let out = []; for (const x of a) { a.splice(0, 3); out.push(x); } out", "for (const x of 5) {}", "for (const x of {}) {}", "for (const x of null) {}", "let u; for (const x of u) {}",
  "for (const [a] of [1]) {}", "for (const {a} of [null]) {}", "let o = {list: 1}; for (const x of o.list) {}", "[...{}]", "Array.from({length: 2, 0: 'a'})",
];

const render = v => Array.isArray(v) ? "[" + v.map(renderValue).join(", ") + "]"
  : "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
const renderFunction = f => f.name ? `[Function: ${f.name}]` : "[Function (anonymous)]";
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : typeof x === "function" ? renderFunction(x) : (x !== null && typeof x === "object" ? render(x) : String(x));
const show = v => typeof v === "string" ? JSON.stringify(v) : typeof v === "function" ? renderFunction(v) : (v !== null && typeof v === "object" ? render(v) : String(v));
const lines = [];
for (const source of cases) {
  const logged = [];
  const log = (...args) => { logged.push("log\t" + util.format(...args).replace(/(\n( *)at (?:[^\n()]* \([^\n()]*\)|[^\n ]*:\d+:\d+))+/g, (_, frame, indent) => "\n" + indent + "at <anonymous>")); };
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
  lines.push(JSON.stringify(source) + "\t" + JSON.stringify([...logged, result].join("\n")));
}
process.stdout.write(lines.join("\n") + "\n");
