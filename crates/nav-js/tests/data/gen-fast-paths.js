// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory, with Node.js 24 in the UTC time zone:
//   TZ=UTC node tests/data/gen-fast-paths.js > tests/data/fast-paths.tsv
// Generates tests/data/fast-paths.tsv: what the fast paths of the engine
// answer without the long way (section M6z of docs/compilation.md), next to
// what must still take it. Property reads and writes of the typed
// interpreter, with written and computed keys, against symbols,
// accessors, read-only properties, prototypes, arrays, functions,
// `arguments`, dates and the hint each site keeps; `+` and comparisons of
// two numbers in dynamic operations, against every other kind; `%` in
// machine code; integers printed without float formatting; calls whose
// argument vectors are reused. Run by Node.js in a fresh realm each, with
// the harness and the time zone rule of tests/data/gen-dates.js (one case
// prints a date).
const util = require("util");
const vm = require("vm");

if (process.env.TZ !== "UTC" || new Date(0).getTimezoneOffset() !== 0) {
  throw new Error("run with TZ=UTC");
}
const english = new Intl.DateTimeFormat("en-US", { timeZone: "UTC", timeZoneName: "long" })
  .formatToParts(0).find(part => part.type === "timeZoneName").value;
const local = /\(([^()]*)\)$/.exec(new Date(0).toString())[1];
const normalise = text => text.split(`GMT+0000 (${local})`).join(`GMT+0000 (${english})`);

// Shows -0 apart from 0, in the results of the programs below.
const SHOW = "const show = (x) => x === 0 && 1 / x < 0 ? '-0' : String(x);";

const cases = [
  // Symbols on the property paths: never the fast path, always the checks
  // of the long way.
  "const s = Symbol('k'); const o = {[s]: 1, a: 2}; [o[s], o.a]",
  "const s = Symbol('k'); const o = {[s]: 1}; o[s] = 3; [o[s], Object.getOwnPropertySymbols(o).length]",
  "const s = Symbol('k'); const o = {[s]: 1, a: 2}; const c = Object.create(o); [c[s], c.a, s in c, c.hasOwnProperty(s)]",
  "const s = Symbol('k'); const o = {[s]: 1}; const c = Object.create(Object.create(o)); c[s] = 5; [c[s], o[s], Object.getOwnPropertySymbols(c).length]",
  "({})[Symbol.iterator]",
  "const o = {a: 1}; [o[Symbol.iterator], o[Symbol.toStringTag], o.a]",
  "const a = [1, 2]; [typeof a[Symbol.iterator], a[Symbol.iterator] === Array.prototype.values]",
  "function f() {} const s = Symbol(); f[s] = 1; [f[s], typeof f[Symbol.iterator]]",
  "const d = new Date(0); const s = Symbol(); d[s] = 1; [d[s], d.getTime()]",
  // A symbol where the site's hint points: the symbol key sits at the
  // place the name was found before.
  "const s = Symbol('k'); function g(o, k) { return o[k]; } const o = {[s]: 'sym', a: 'name'}; [g(o, 'a'), g(o, s), g({a: 1, [s]: 2}, s), g({a: 1, [s]: 2}, 'a')]",
  "const s = Symbol('k'); function g(o) { return o.a; } [g({a: 1}), g({[s]: 2}), g({[s]: 3, a: 4})]",
  "const s = Symbol('k'); function w(o, k, v) { o[k] = v; return o[k]; } const o = {a: 0, [s]: 0}; [w(o, 'a', 1), w(o, s, 2), w(o, 'a', 3), w(o, s, 4), Object.keys(o).length, Object.getOwnPropertySymbols(o).length]",
  "const s = Symbol('k'); function w(o, v) { o.a = v; return o.a; } const o = {[s]: 0}; [w(o, 1), w(o, 2), Object.keys(o).join(), o[s]]",
  "(function () { return typeof arguments[Symbol.iterator]; })(1, 2)",
  "const s = Symbol('k'); const o = {}; Object.defineProperty(o, s, {value: 1}); o[s] = 2; o[s]",
  "'use strict'; const s = Symbol('k'); const o = {}; Object.defineProperty(o, s, {value: 1}); o[s] = 2;",
  "const s = Symbol('k'); const o = {get [s]() { return 7; }}; o[s]",
  // Accessors and attributes on the paths of the typed interpreter.
  "const p = {set x(v) { this._x = v * 2; }, get y() { return this._x + 1; }}; const o = Object.create(p); o.x = 5; [o._x, o.y, o.hasOwnProperty('x'), Object.keys(o).join()]",
  "const p = {set x(v) { this.seen = v; }}; function w(o) { o.x = 3; return o.seen; } [w(Object.create(p)), w({x: 0}), w(Object.create(p))]",
  "const o = {}; Object.defineProperty(o, 'x', {value: 1, writable: false}); o.x = 2; o.x",
  "'use strict'; const o = {}; Object.defineProperty(o, 'x', {value: 1, writable: false}); o.x = 2; o.x",
  "function w(o) { o.x = 9; return o.x; } const a = {x: 1}; const b = {}; Object.defineProperty(b, 'x', {value: 1, enumerable: true}); [w(a), w(b), w(a), w(b)]",
  "function w(o) { 'use strict'; o.x = 9; return o.x; } const a = {x: 1}; const b = {}; Object.defineProperty(b, 'x', {value: 1}); const r = [w(a)]; try { w(b); } catch (e) { r.push(String(e)); } r.push(w(a)); r",
  "const p = {}; Object.defineProperty(p, 'x', {value: 1}); const o = Object.create(p); o.x = 2; [o.x, o.hasOwnProperty('x')]",
  "'use strict'; const p = {}; Object.defineProperty(p, 'x', {value: 1}); const o = Object.create(p); o.x = 2;",
  "const a = {get v() { return this.n * 10; }}; const b = Object.create(a); const c = Object.create(b); c.n = 4; [c.v, b.v]",
  "const a = {v: 1}; const b = Object.create(a); const c = Object.create(b); function r(o) { return o.v; } const x = [r(c), r(b)]; Object.defineProperty(b, 'v', {get() { return 2; }}); x.push(r(c), r(b), r(a)); x",
  "const o = {get g() { return 1; }}; o.g = 5; o.g",
  "'use strict'; const o = {get g() { return 1; }}; o.g = 5;",
  "const o = {_v: 1, get v() { return this._v; }, set v(x) { this._v = x * 2; }}; o.v += 3; o.v++; [o._v, o.v]",
  "const o = {get a() { return 'got'; }}; function r(x) { return x.a; } [r({a: 1}), r(o), r({a: 2}), r(o)]",
  "const o = {set a(v) { this.b = v; }}; function w(x, v) { x.a = v; return x.b; } [w({a: 1}, 1), w(o, 2), w({a: 3}, 3), w(o, 4), o.a]",
  // Deleting, adding, and properties that move.
  "const o = {a: 1, b: 2, c: 3}; delete o.a; o.a = 4; [Object.keys(o).join(), o.a]",
  "function r(o) { return o.c; } const o = {a: 1, b: 2, c: 3}; const x = r(o); delete o.a; const y = r(o); delete o.b; [x, y, r(o), r({c: 9}), r({a: 0, b: 0, d: 0})]",
  "function w(o, v) { o.c = v; } const o = {a: 1, b: 2, c: 3}; w(o, 4); delete o.a; w(o, 5); delete o.c; w(o, 6); [Object.keys(o).join(), o.c]",
  "const o = {x: 1}; delete o.x; [o.x, 'x' in o, (o.x = 2, o.x)]",
  "function g(o) { return o.k; } [{k: 1}, {a: 0, k: 2}, {a: 0, b: 0, k: 3}, {k: 4, a: 0}, {a: 1}, Object.create({k: 6}), Object.create({a: 0, k: 7})].map((o) => g(o))",
  "function s(o, v) { o.k = v; return o.k; } const os = [{k: 1}, {a: 0, k: 2}, {a: 0}, Object.create({k: 0})]; const r = os.map((o, i) => s(o, i * 10)); [r.join(), os.map((o) => Object.keys(o).join('+')).join()]",
  "let total = 0; const os = [{a: 1, b: 2}, {b: 3, a: 4}, {c: 0, a: 5}]; for (let i = 0; i < 30; i++) { const o = os[i % 3]; total += o.a; o.a = o.a + 1; } [total, os[0].a, os[1].a, os[2].a]",
  "const o = {__proto__: {b: 2}, a: 1}; function r(x) { return x.b; } const before = r(o); o.__proto__ = {b: 3}; [before, r(o), o.__proto__.b]",
  "const o = Object.create(null); o.a = 1; function r(x) { return x.a; } [r(o), r(Object.create(o)), Object.create(o).zz]",
  "const o = {a: 1}; [o.toString === Object.prototype.toString, o.hasOwnProperty('a'), o.zz, o.constructor === Object]",
  // Arrays.
  "const a = [1, 2]; a.name = 'x'; a[2] = 3; [a.name, a.length, a[2], Object.keys(a).join()]",
  "const a = [1, 2]; a.p = 1; a[0] = 9; a[1]++; a[1] += 10; [a[0], a[1], a.p, a.length]",
  "const a = [1]; a[3] = 4; [a[1], a[2], a[3], a[7], a.length]",
  "const a = [1, 2, 3]; [a[-1], a[3], a[1.5], a['1'], a['01'], a[4294967295], a.length]",
  "const a = []; for (let i = 0; i < 5; i++) a[i] = i * i; a[a.length] = 99; a",
  "function w(a, i, v) { a[i] = v; return a.length; } const a = [0]; [w(a, 0, 1), w(a, 1, 2), w(a, 5, 3), a[3], a[5]]",
  "const a = [1, 2]; a[Symbol.iterator] === [].values ? a.length : -1",
  "const a = [[1, 2], [3, 4]]; let s = 0; for (let i = 0; i < 2; i++) for (let j = 0; j < 2; j++) { a[i][j] *= 2; s += a[i][j]; } [s, a[1][0]]",
  // Functions and their prototype.
  "function F() {} const p1 = F.prototype; F.prototype = {z: 1}; const o = new F(); [p1.constructor === F, o.z, F.prototype.z, Object.getPrototypeOf(o) === F.prototype]",
  "function F() {} F.prototype.m = function () { return 7; }; const o = new F(); [o.m(), F.prototype.constructor === F, o.constructor === F]",
  "function f() {} f.count = 0; for (let i = 0; i < 3; i++) f.count++; f.count += 10; [f.count, f.length, f.name]",
  "function f(a, b) {} f.length = 5; f.name = 'g'; [f.length, f.name]",
  "'use strict'; function f(a, b) {} f.length = 5;",
  "const f = () => 1; f.x = 2; [f.x, f.prototype, f.length]",
  "class A { m() { return 1; } } A.s = 2; const a = new A(); a.m = () => 3; [A.s, a.m(), A.prototype.m()]",
  // `arguments`.
  "function f(a, b) { return [arguments.length, arguments[0], arguments[2], arguments[5]]; } f(1, 2, 3)",
  "function f() { arguments[0] = 9; arguments.length = 1; return [arguments[0], arguments[1], arguments.length]; } f(1, 2)",
  "function f() { let s = 0; for (let i = 0; i < arguments.length; i++) s += arguments[i]; return s; } [f(), f(1), f(1, 2, 3)]",
  "function f() { 'use strict'; arguments.x = 1; return arguments.x + arguments.length; } f(5)",
  // Objects of built-in kinds.
  "const d = new Date(5); d.foo = 1; d.foo += 1; [d.foo, d.getTime()]",
  "const e = new Error('m'); e.code = 1; e.message = 'n'; [e.code, e.message, String(e)]",
  "const m = new Map(); m.x = 1; m.x++; [m.x, m.size]",
  "const m = new Map(); m.size = 3; m.size",
  "'use strict'; const m = new Map(); m.size = 3;",
  "Math.zz = 1; [Math.zz, Math.PI > 3]",
  "const r = /a/g; r.lastIndex = 2; r.x = 1; [r.lastIndex, r.x]",
  // `+`, `<`, `<=` and `==` on values whose kind is known only when they
  // run: two numbers take the fast path, anything else the conversions.
  "const xs = [-0, 'x', 1]; const r = xs[0] + xs[0]; [r, 1 / r]",
  "const xs = [-0, 'x', 0]; [1 / (xs[0] + xs[2]), 1 / (xs[2] + xs[0])]",
  "const xs = [NaN, 'x', 1]; [xs[0] < xs[2], xs[2] < xs[0], xs[0] <= xs[0], xs[0] == xs[0], xs[2] <= xs[2]]",
  "const xs = [1, 'x', 2.5, -Infinity, Infinity]; [xs[0] + xs[2], xs[0] < xs[2], xs[2] <= xs[2], xs[3] < xs[4], xs[3] + xs[4], xs[0] == xs[0]]",
  "const xs = [1, Symbol('s')]; xs[0] + xs[1]",
  "const xs = [1, Symbol('s')]; xs[1] < xs[0]",
  "1 + Symbol()",
  "Symbol() < 1",
  "const xs = [1, {valueOf() { return 2; }}]; xs[1] + xs[0]",
  "({valueOf() { return 2; }}) + 1",
  "const xs = [1, '2']; [xs[0] + xs[1], xs[1] + xs[0], xs[0] < xs[1], xs[1] <= xs[0], xs[0] == xs[1]]",
  "1 + '2'",
  "const xs = [1, new Date(5)]; [xs[1] + xs[0], xs[1] < xs[0], xs[1] == 5, xs[0] <= xs[1]]",
  "new Date(5) + 1",
  "const xs = [1, null, undefined, true]; [xs[1] + xs[0], xs[2] + xs[0], xs[3] + xs[0], xs[1] < xs[0], xs[2] < xs[0], xs[3] <= xs[0], xs[1] == 0, xs[2] == xs[1]]",
  "[null + 1, undefined + 1, true + 1]",
  "function add(a, b) { return a + b; } [add(1, 2), add('a', 1), add(-0, -0), add(1, '2'), add(null, 1)].map(String)",
  "function lt(a, b) { return a < b; } function le(a, b) { return a <= b; } [lt(NaN, 1), lt(1, NaN), le(NaN, NaN), lt(1, 2), le(2, 2), lt('10', '9'), lt(10, '9'), le(null, 0), lt(undefined, 1), lt(-0, 0), le(-0, 0)]",
  "function eq(a, b) { return a == b; } [eq(1, 1), eq(NaN, NaN), eq(-0, 0), eq(1, '1'), eq(null, undefined), eq(0, null), eq({valueOf() { return 3; }}, 3)]",
  "const xs = [5, '2', null, undefined, true, new Date(5), {valueOf() { return 2; }}, -0, 0]; [xs[0] - xs[1], xs[0] - xs[2], xs[0] - xs[3], xs[0] - xs[4], xs[0] - xs[5], xs[0] - xs[6], xs[5] - xs[6], 1 / (xs[7] - xs[8]), 1 / (xs[8] - xs[8])]",
  "const xs = [1, Symbol('s')]; xs[0] - xs[1]",
    "const xs = [2, 'x']; let s = 0; for (let i = 0; i < 100; i++) s = s + xs[0]; [s, xs[0] + xs[0] + xs[1]]",
];

// `%` of every pair of these, in machine code: a function of two numbers,
// and a loop of numbers in one.
const REM = ["-1", "1", "-6", "3", "-0", "0", "5", "7", "-7", "-3", "2**31", "-(2**31)", "2**53", "2**53-1", "5.5", "2", "NaN", "Infinity", "-Infinity", "2**53+2", "-(2**53-1)", "1e300", "0.5", "-2.5"];
const pairs = REM.flatMap((a) => REM.map((b) => [a, b]));
cases.push(
  `${SHOW} function rem(a, b) { return a % b; } [${pairs.map(([a, b]) => `rem(${a}, ${b})`).join(", ")}].map(show).join(' ')`,
  `${SHOW} function remLoop(a, b, n) { let r = 0; for (let i = 0; i < n; i++) r = a % b; return r; } [${pairs.map(([a, b]) => `remLoop(${a}, ${b}, 3)`).join(", ")}].map(show).join(' ')`,
  "function sum(n, m) { let s = 0; for (let i = -n; i < n; i++) s += (i * 7) % m; return s; } [sum(1000, 3), sum(1000, 1000003), sum(5000, 7), sum(33, 1)]",
  "function rem(a, b) { return a % b; } [rem(-6, 3), rem(-0, 5), rem(6, 3), rem(-7, 7)].map((x) => 1 / x)",
);

// Integers, and what is near them, printed three ways.
const INTS = ["0", "-0", "1", "-1", "2**31", "-(2**31)", "2**32", "2**53-1", "2**53", "-(2**53-1)", "-(2**53)", "2**53+2", "1e21", "1e21-65536", "123456789012345680000", "0.1", "-1.5", "1e-7", "NaN", "Infinity", "-Infinity", "4294967295", "999999999999999", "1e15", "1e16"];
cases.push(
  `const xs = [${INTS.join(", ")}]; xs.map((n) => String(n) + ' ' + \`\${n}\` + ' ' + (n + '')).join(' | ')`,
  `function p(n) { return n + ''; } [${INTS.join(", ")}].map(p).join(' | ')`,
  "let h = 0; let len = 0; for (let i = -3000; i < 3000; i++) { const n = i * i * i * 33331 + i; const s = String(n); len += s.length; for (let j = 0; j < s.length; j++) h = (h * 31 + s.charCodeAt(j)) % 1000000007; } [h, len]",
  "let out = ''; for (let i = 0; i < 4000; i += 37) { out += (2 ** 53 - i) + ',' + (-(2 ** 53) + i) + ',' + (i * 1e12) + ';'; } [out.length, out.slice(0, 80), out.slice(-80)]",
  "let h = 0; for (let i = 0; i < 2000; i++) { const s = `${i * 4503599627370 - 4503599627370495}`; for (let j = 0; j < s.length; j++) h = (h * 33 + s.charCodeAt(j)) % 1000000007; } h",
);

// Calls whose argument vectors and frames are reused.
cases.push(
  "function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); } fib(15)",
  "function depth(o, n) { return n === 0 ? o.v : depth({v: o.v + 1}, n - 1); } depth({v: 0}, 150)",
  "[1, 2, 3].map((x) => [x].map((y) => y * 2))",
  "[1, 2, 3].map((x) => [x, x + 1].map((y) => [y].map((z) => z * x)).join('/')).join(' ')",
  "function f(a, b, c) { return [a, b, c].map(String).join(); } [f(), f(1), f(1, 2, 3, 4), f(...[5, 6, 7, 8])]",
  "function f(a, ...rest) { return [a, rest.length, rest.join('+')]; } [f(), f(1), f(1, 2, 3)].map((x) => x.join(':')).join(' ')",
  "function f(x) { if (x === 2) throw new Error('two'); return x * 10; } const r = []; for (const x of [1, 2, 3]) { try { r.push(f(x)); } catch (e) { r.push(e.message); } } r.push(f(4)); r",
  "function f(x) { if (x > 1) throw x; return f(x + 1) + 1; } let r; try { r = f(0); } catch (e) { r = 'caught ' + e; } [r, (() => { try { return f(5); } catch (e) { return e; } })()]",
  "const seen = []; let r; try { [1, 2, 3].forEach((x) => { seen.push(x); if (x === 2) throw new Error('stop'); }); } catch (e) { r = e.message; } [r, seen.join(), [4, 5].map((x) => x + 1).join()]",
  "let r; try { [3, 1, 2].sort((a, b) => { if (a === 2 || b === 2) throw 'cmp'; return a - b; }); } catch (e) { r = e; } [r, [3, 1, 2].sort((a, b) => a - b).join()]",
  "let r; try { [1, 2, 3].reduce((a, x) => { if (x === 3) throw new TypeError('r'); return a + x; }, 0); } catch (e) { r = String(e); } [r, [1, 2, 3].reduce((a, x) => a + x, 0)]",
  "const kept = Array.of(1, 2, 3); const a = Array.from([4, 5], (x, i) => x * 10 + i); const b = [...kept, ...a]; Math.max(...b) + ':' + b.join() + ':' + kept.join()",
  "function f() { return arguments; } const a = f(1, 2); const b = f(3); [a[0], a[1], a.length, b[0], b.length]",
  "function f(x) { return x; } const fs = [1, 2, 3].map((x) => () => f(x)); fs.map((g) => g()).join()",
  "const o = {n: 0, inc() { this.n++; return this; }}; o.inc().inc().inc(); [o.n, [1, 2].map(function (x) { return this.k * x; }, {k: 3}).join()]",
  "function outer() { return [1, 2, 3].map((x) => inner(x)); } function inner(y) { return [y, y].reduce((a, b) => a + b); } outer()",
  "const m = new Map([[1, 'a'], [2, 'b']]); const r = []; m.forEach((v, k) => { r.push(k + v); if (k === 1) [9].forEach((z) => r.push(z)); }); r",
  "function bound(a, b) { return this.v + a + b; } const g = bound.bind({v: 1}, 10); [g(100), g(200, 999), g.call({v: 5}, 1)]",
  "function f(a, b) { return a + b; } [f.call(null, 1, 2), f.apply(null, [3, 4]), f.apply(null, [5])]",
);

const render = v => Array.isArray(v) ? "[" + v.map(renderValue).join(", ") + "]"
  : "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
const renderFunction = f => f.name ? `[Function: ${f.name}]` : "[Function (anonymous)]";
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : typeof x === "function" ? renderFunction(x) : (x !== null && typeof x === "object" ? render(x) : String(x));
const show = v => typeof v === "string" ? JSON.stringify(v) : typeof v === "function" ? renderFunction(v) : (v !== null && typeof v === "object" ? render(v) : String(v));
const lines = [];
for (const source of cases) {
  const logged = [];
  const log = (...args) => { logged.push("log\t" + normalise(util.format(...args).replace(/(\n( *)at (?:[^\n()]* \([^\n()]*\)|[^\n ]*:\d+:\d+))+/g, (_, frame, indent) => "\n" + indent + "at <anonymous>"))); };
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
  lines.push(JSON.stringify(source) + "\t" + JSON.stringify(normalise([...logged, result].join("\n"))));
}
process.stdout.write(lines.join("\n") + "\n");
