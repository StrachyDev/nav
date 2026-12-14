// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-realm.js > tests/data/realm.tsv
// Generates tests/data/realm.tsv: several classic scripts run one after
// the other in one realm, as a page runs its `<script>` elements, each
// followed by its microtasks. First column: the scripts, as a JSON array;
// second: what they logged and the result of each, one line per script.
const util = require("util");
const vm = require("vm");

const cases = [
  // Globals shared between scripts, retyped by later ones.
  ["let n = 1; function get() { return n + 1; } function unused(x) { return x * 2; }", "n = 'a'; [get(), unused(3), unused('b')]"],
  ["var x = 1;", "x"], ["var x = 1;", "var x; x"], ["var x = 1;", "var x = 2; x"], ["let v = 1;", "v = 'str';", "v + 1"],
  ["let v = 1; function twice() { return v * 2; }", "v = 'a'; twice()"], ["let x = 1; function read() { return x; }", "x = 5;", "read()"],
  ["function add(a, b) { return a + b; }", "add(1, 2)", "add('a', 'b')", "add([1], {})"], ["const k = {v: 1};", "k.v = 2; k.v"],
  ["let count = 0; const add = () => ++count;", "add(); add(); count"], ["let a = [];", "a.push(1); a", "a.length"], ["let fns = [];", "fns.push(() => 1);", "fns[0]()"],
  ["let total = 0;", "for (let i = 0; i < 5; i++) total += i; total"], ["for (var i = 0; i < 3; i++) {}", "i"], ["let q = 1;", "{ let q = 2; q }", "q"],
  ["function fact(n) { return n <= 1 ? 1 : n * fact(n - 1); }", "fact(10)"], ["let o = {n: 0}; function inc() { o.n++; return o.n; }", "inc(); inc()", "o.n"],
  ["function even(n) { return n === 0 ? true : odd(n - 1); }", "function odd(n) { return n === 0 ? false : even(n - 1); }", "even(10)"],
  ["let m = new Map([[1, 2]]);", "m.get(1)"], ["class A { m() { return 'a'; } }", "class B extends A {}", "new B().m()"], ["function f() {}", "f.name"],
  ["f(); function f() { return 1; }", "f()"], ["let s = 'x'; var t = s + 'y';", "s + t"], ["const c = 1;", "c"],
  // Redeclarations.
  ["let x = 1;", "let x = 2;", "x"], ["let x = 1;", "var x = 2;", "x"], ["var x = 1;", "let x = 2;", "x"], ["function f() {}", "let f = 1;", "typeof f"],
  ["let f = 1;", "function f() {}", "f"], ["class A {}", "class A {}"], ["const c = 1;", "const c = 2;"], ["var v;", "function v() {}", "typeof v"],
  ["function f() { return 1; }", "function f() { return 2; }", "f()"], ["function f() { return 1; } let g = f;", "function f() { return 2; }", "[f(), g()]"],
  ["const c = 1;", "c = 2", "c"], ["let x = 1;", "let y = 1; let x = 2;", "y"], ["let x = 1;", "var y = 1; let x = 2;", "typeof y"],
  // Names declared by later scripts, and names nobody declares.
  ["function g() { return later; }", "let later = 'L';", "g()"], ["function g() { return later; }", "g()"], ["typeof later", "let later = 1;", "typeof later"],
  ["function f() { return typeof g; }", "f()", "function g() {}", "f()"], ["let r; try { missing; } catch (e) { r = e.name + ': ' + e.message; } r"],
  ["function set() { later = 2; }", "let later = 1;", "set(); later"], ["'use strict'; function set() { nobody = 2; }", "set()"],
  ["function g() { return z; }", "g(); let z = 1;", "z", "z = 2", "typeof z"], ["let y = (() => { throw 1; })();", "y"], ["let y = (() => { throw 1; })();", "y = 2"],
  ["let y = (() => { throw 1; })();", "let y = 3;"], ["let y = (() => { throw 1; })();", "var y;"], ["throw 'x'; let b = 1;", "b"], ["let a = 1; throw 'x';", "a"],
  ["let s = 1; (", "s"], ["let s = 1; (", "let s = 2; s"], ["throw new Error('first')", "'second runs'"], ["function g() { return h(); }", "g()", "function h() { return 'h'; }", "g()"],
  ["function later() { return 1; }", "later = 5; later"], ["let w = 1; function getW() { return w; }", "{ let w = 2; [w, getW()] }"],
  ["var u = 1; function f() { var u = 2; return u; }", "[f(), u]"], ["let arr = [1, 2, 3];", "const [p, ...rest] = arr; rest", "p"],
  ["throw 0; let z = 1;", "z++"], ["throw 0; let z = 1;", "z += 1"], ["throw 0; let z = 1;", "function f() { return z; } typeof f"], ["let n = 1;", "n++; n"], ["let n = 1;", "++n"],
  ["let n = 'a';", "n++; n"], ["var s = 'x';", "s += 'y'; s"], ["let o = {valueOf() { return 4; }};", "let r = o; r++; r"], ["const c = 1;", "c++"], ["'use strict'; nobody++"], ["nobody++"],
  ["'use strict'; let r; try { nobody = 1; } catch (e) { r = e.message; } r"], ["class Base { constructor(v) { this.v = v; } }", "class Derived extends Base { get twice() { return this.v * 2; } }", "new Derived(4).twice"],
  ["function make() { let c = 0; return () => ++c; } const counter = make();", "counter(); counter()", "counter()"], ["let cache = new Map();", "function memo(k) { if (!cache.has(k)) cache.set(k, k * k); return cache.get(k); }", "memo(3) + memo(3) + cache.size"],
  ["let list = [3, 1, 2];", "list.sort((a, b) => a - b); list.join()"], ["function outer() { return inner(); } function inner() { return 'in'; }", "outer()"],
  ["let x = 1;", "function shadow() { let x = 2; return x; } [shadow(), x]"], ["var f = 1;", "function f() {}", "typeof f"], ["function f() {}", "var f = 1;", "typeof f"],
  ["let fail = () => { throw new TypeError('bad'); };", "let r; try { fail(); } catch (e) { r = e instanceof TypeError; } r"],
  ["async function load() { await null; return 'loaded'; }", "let result; load().then((v) => { result = v; });", "result"],
  ["let pending = []; function later(f) { pending.push(f); }", "later(() => console.log('ran later')); pending.length", "pending.forEach((f) => f()); 'flushed'"],
  // The global object.
  ["var x = 1;", "globalThis.x"], ["globalThis.y = 2;", "y"], ["var z = 1; globalThis.z = 5;", "z"], ["function f() {}", "typeof globalThis.f"], ["let l = 1;", "globalThis.l"],
  ["this === globalThis"], ["function f() { return this; }", "f() === globalThis"], ["'use strict'; function f() { return this; }", "f()"], ["undeclared = 3;", "undeclared + globalThis.undeclared"],
  ["'use strict'; undeclared = 3"], ["globalThis.Map === Map"], ["var x = 1;", "Object.keys(globalThis).includes('x')"], ["var x = 1;", "[delete globalThis.x, x]"],
  ["globalThis.g = 1;", "delete globalThis.g; typeof g"], ["globalThis.p = 7;", "var p; p"], ["globalThis.p = 7;", "var p = 8; globalThis.p"], ["const arrow = () => this; arrow() === globalThis"],
  ["typeof globalThis"], ["globalThis.n = 1;", "n++; n"], ["var counter = 0; function inc() { counter++; }", "globalThis.inc(); globalThis.inc(); counter"],
  ["Object.defineProperty(globalThis, 'ro', { value: 1, writable: false }); 0", "ro = 2; ro"], ["function g() { return 1; }", "globalThis.g = () => 2; g()"],
  ["var later;", "function read() { return later; }", "globalThis.later = 'set'; read()"], ["const o = { m() { return this === globalThis; } }; const m = o.m;", "[o.m(), m()]"],
  ["typeof notThere"], ["globalThis.notThere"], ["let r; try { notThere; } catch (e) { r = e.message; } r"],
  ["typeof global"], ["typeof process"], ["let r; try { require('x'); } catch (e) { r = e.message; } r"],
  ["const o = Object.defineProperties({}, { a: { value: 1, enumerable: true }, b: { get() { return 2; } } }); [o.a, o.b, Object.keys(o).join()]"],
  ["let r; try { Object.defineProperties({}, { a: { value: 1 }, b: 5 }); } catch (e) { r = e.message; } r"], ["let r; try { Object.defineProperties(1, {}); } catch (e) { r = e.message; } r"],
  ["const café = 1; const ñandú = café + 1; const π = 3; [café, ñandú, π]"], ["var żółw = 'ok';", "globalThis.żółw"],
  // Microtasks after each script.
  ["let log = []; Promise.resolve().then(() => log.push('micro1'));", "log.push('script2'); log.join()"],
  ["async function f() { await null; return 'done'; }", "f().then((v) => console.log(v)); 'sync'", "'third'"],
  ["let p = Promise.resolve(1);", "p.then((v) => console.log('then', v)); console.log('sync')"],
  ["let resolveIt; let p = new Promise((r) => { resolveIt = r; }); p.then((v) => console.log('got', v));", "resolveIt('value'); 'resolved'"],
];

const render = v => Array.isArray(v) ? "[" + v.map(renderValue).join(", ") + "]"
  : "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
const renderFunction = f => f.name ? `[Function: ${f.name}]` : "[Function (anonymous)]";
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : typeof x === "function" ? renderFunction(x) : (x !== null && typeof x === "object" ? render(x) : String(x));
const show = v => typeof v === "string" ? JSON.stringify(v) : typeof v === "function" ? renderFunction(v) : (v !== null && typeof v === "object" ? render(v) : String(v));
const lines = [];
for (const scripts of cases) {
  const out = [];
  const log = (...args) => { out.push("log\t" + util.format(...args)); };
  const sandbox = {};
  const context = vm.createContext(sandbox, { microtaskMode: "afterEvaluate" });
  sandbox.console = vm.runInContext("(log) => { const l = (...a) => log(...a); return { log: l, info: l, warn: l, error: l, debug: l }; }", context)(log);
  const RealmError = vm.runInContext("Error", context);
  for (const source of scripts) {
    let script;
    try { script = new vm.Script(source); }
    catch (e) { out.push("error\tSyntax\t" + e.message); continue; }
    try { out.push("ok\t" + show(script.runInContext(context))); }
    catch (e) { out.push("error\tUncaught\t" + (e instanceof RealmError ? Error.prototype.toString.call(e) : String(e))); }
  }
  lines.push(JSON.stringify(scripts) + "\t" + JSON.stringify(out.join("\n")));
}
process.stdout.write(lines.join("\n") + "\n");
