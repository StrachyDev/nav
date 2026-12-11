// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-user-conversions.js > tests/data/user-conversions.tsv
// Generates tests/data/user-conversions.tsv: objects converted through
// the `toString` and `valueOf` the script defines, by the operators,
// templates, `String`, `Number`, `join` and property keys, run by Node.js
// in a fresh realm each. Columns and display as in
// tests/data/gen-exceptions.js.
const util = require("util");
const vm = require("vm");

const A = "class A { toString() { return 'A!'; } } ";
const N = "class N { valueOf() { return 5; } } ";
const cases = [
  A + "String(new A())", A + "'' + new A()", A + "`${new A()}`", A + "new A() + 1", A + "1 + new A()", A + "new A() + new A()", A + "new A() == 'A!'", A + "new A() === 'A!'",
  A + "new A() < 'B'", A + "[new A(), 1].join()", A + "[new A(), 1].join(' - ')", A + "String([new A()])", A + "[[new A()], 2] + ''", A + "let a = [new A()]; a.push(a); a.join()",
  A + "let o = {}; o[new A()] = 1; Object.keys(o).join()", A + "let o = {'A!': 'found'}; o[new A()]", A + "Number(new A())", A + "+new A()", A + "new A() * 1",
  N + "new N() * 2", N + "new N() + 1", N + "new N() + ''", N + "String(new N())", N + "`${new N()}`", N + "new N() > 3", N + "new N() == 5", N + "new N() === 5", N + "new N() == null",
  N + "Number(new N())", N + "+new N()", N + "-new N()", N + "let x = new N(); x++; x", N + "let x = new N(); x += 1; x", N + "let o = {p: new N()}; o.p *= 3; o.p", N + "let o = {p: new N()}; o.p++; o.p",
  N + "new N() - new N()", N + "new N() ** 2", N + "new N() % 3", N + "new N() | 0", N + "[new N()] + ''", N + "new N() == '5'", N + "new N() == true", N + "let n = new N(); n == n",
  "let log = []; let a = {valueOf() { log.push('a'); return 1; }}; let b = {valueOf() { log.push('b'); return 2; }}; let r = [a < b, b > a, a + b, b - a]; log.join() + ' ' + r.join()",
  "let o = {valueOf() { return {}; }, toString() { return 'fallback'; }}; o + ''", "let o = {valueOf() { return {}; }, toString() { return {}; }}; let r; try { r = o + ''; } catch (e) { r = String(e); } r",
  "let o = {toString() { throw new Error('inside'); }}; let r; try { r = '' + o; } catch (e) { r = e.message; } r", "let o = {get toString() { return () => 'from getter'; }}; '' + o",
  "let o = {toString: 5}; let r; try { r = '' + o; } catch (e) { r = String(e); } r", "let o = {toString: 5, valueOf() { return 'v'; }}; '' + o", "let p = {toString() { return 'p'; }}; let o = Object.create(p); '' + o",
  "function f() {} f.toString = () => 'F'; '' + f", "let f = () => 1; f.valueOf = () => 10; f * 2", "class E extends Error { toString() { return 'custom'; } } '' + new E('x')",
  "class E extends Error { toString() { return 'custom'; } } String(new E('x'))", "class B { toString() { return 'B'; } } class C extends B {} '' + new C()", "class B { toString() { return 'B'; } } class C extends B { toString() { return 'C' + super.toString(); } } `${new C()}`",
  "let o = {toString() { return '7'; }}; o * 2", "let o = {valueOf() { return '3'; }}; o * 2", "let o = {toString() { return 'x'; }, valueOf() { return 1; }}; [o + '', `${o}`, String(o), o * 2].join()",
  "let o = {valueOf() { return true; }}; o + 1", "let o = {valueOf() { return null; }}; o + 1", "let o = {valueOf() { return undefined; }}; o + 1", "let o = {valueOf() { return 'str'; }}; o < 'tz'",
  "let calls = 0; let o = {toString() { calls++; return 'k'; }}; let t = {}; t[o] = 1; t[o] += 1; calls + ':' + t.k", "let o = {toString() { return 'len'; }}; ({len: 3})[o]",
  "let o = {toString() { return 'length'; }}; [1, 2][o]", "let o = {toString() { return '1'; }}; ['a', 'b'][o]", "let o = {toString() { return 'm'; }}; let x = {m() { return 'called'; }}; x[o]()",
  "let o = {toString() { return 'q'; }}; 'q' in {q: 1} && o in {q: 1}", "let o = {toString() { return 'd'; }}; let x = {d: 1}; delete x[o]; 'd' in x",
  "let counter = {n: 0, valueOf() { return ++this.n; }}; counter + counter", "let o = {valueOf() { return 2; }}; let arr = [3, 1]; arr[o - 1]",
  "let o = {toString() { return 'x'; }}; o.toString() + String(o)", "let o = {toString() { return 'abc'; }}; `${o}`.length",
  "let o = {toString() { return 'p'; }}; console.log(o); console.log('' + o)", "let o = {toString() { return 'j'; }}; JSON.stringify({o})",
  "class Money { constructor(c) { this.c = c; } valueOf() { return this.c; } toString() { return '$' + this.c; } } let m = new Money(3); [m + m, `${m}`, m > 2, m * 2].join('|')",
  "class V { constructor(x, y) { this.x = x; this.y = y; } toString() { return `(${this.x}, ${this.y})`; } } `point ${new V(1, 2)}`",
  "let o = Object.create(null); o.toString = () => 'np'; '' + o", "let o = Object.create(null); let r; try { r = '' + o; } catch (e) { r = String(e); } r",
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
