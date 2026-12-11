// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-destructuring.js > tests/data/destructuring.tsv
// Generates tests/data/destructuring.tsv: destructuring, spread, rest,
// default parameters, `for...of` and `for...in`, run by Node.js in a fresh
// realm each. Columns and display as in tests/data/gen-exceptions.js.
const util = require("util");
const vm = require("vm");

const cases = [
  // Array patterns.
  "let [a, b] = [1, 2]; a + b", "let [a, , c] = [1, 2, 3]; c", "let [a, b] = [1]; b", "let [a = 5] = []; a", "let [a = 5] = [null]; a", "let [a, ...r] = [1, 2, 3]; r.join()",
  "let [...r] = 'héllo'; r.length", "let [a, b] = 'ab'; a + b", "let [x] = '😀z'; x.length", "let [[a, b], c] = [[1, 2], 3]; a + b + c", "let [a = 1, b = a + 1] = []; a + b",
  "let [a, b = a] = [7]; b", "let [a] = 5", "let [a] = {}", "let o = {}; let [a] = o", "let [a] = null", "let u; let [a] = u", "let [a] = undefined", "const [a, b] = [1, 2]; a = 3",
  "let arr = [1, 2, 3]; let [a, ...r] = arr; r.push(9); arr.length", "let [a, b] = [1, 2, 3, 4]; a + b", "let [] = [1]; 'ok'", "let [a,] = [1, 2]; a", "var [v1, v2] = [3, 4]; v1 * v2",
  "let f = () => [1, 2]; let [a, b] = f(); a - b", "let [a = (() => 'lazy')()] = [0]; a", "let log = []; let [a = log.push('d')] = [1]; log.length", "let [{x}] = [{x: 3}]; x",
  "let [f = function () {}] = []; f.name", "let [g = () => 1] = []; g.name", "let [a, ...[b, c]] = [1, 2, 3]; b + c",
  // Object patterns.
  "let {a, b} = {a: 1, b: 2}; a + b", "let {a: x, b: y} = {a: 1, b: 2}; x * 10 + y", "let {a = 5} = {}; a", "let {a = 5} = {a: null}; a", "let {a: {b}} = {a: {b: 3}}; b", "let {length} = 'abc'; length",
  "let {a, ...rest} = {a: 1, b: 2, c: 3}; Object.keys(rest).join()", "let {['k' + 1]: v} = {k1: 'computed'}; v", "let k = 'z'; let {[k]: v, ...r} = {z: 1, y: 2}; v + Object.keys(r).join()",
  "let {a} = null", "let {a} = undefined", "let u; let {a} = u", "let {} = null", "let {a: {b}} = {}", "let o = {p: null}; let {p: {q}} = o", "let {a, b} = null", "let {['k']: z} = null",
  "let {0: first} = ['x', 'y']; first", "let {1: second, length} = ['x', 'y']; second + length", "let {toString} = 5; typeof toString", "let {a} = 5; a", "let {x = 1, y = x + 1} = {}; y",
  "let {f = function () {}} = {}; f.name", "let o = {get g() { return 'got'; }}; let {g} = o; g", "let log = []; let o = {get a() { log.push('a'); return 1; }, get b() { log.push('b'); return 2; }}; let {b, a} = o; log.join()",
  "let {a, ...r} = {a: 1, get b() { return 'getter'; }}; r.b", "let {...all} = {x: 1, y: 2}; Object.keys(all).join()", "let {...s} = 'ab'; Object.keys(s).join()", "let {...n} = null; 1",
  "let {...r} = [1, 2]; Object.keys(r).join()", "let p = Object.create({inherited: 1}); p.own = 2; let {...r} = p; Object.keys(r).join()", "const {a, b} = {a: 1, b: 2}; a = 5",
  "var {v} = {v: 'var'}; v", "let {a: [x, y]} = {a: [1, 2]}; x + y", "let {a = 1, b: {c = 2} = {}} = {}; a + c", "let {a} = {a: undefined}; a", "let {'quoted key': q} = {'quoted key': 'q'}; q",
  // Assignment patterns.
  "let a = 1, b = 2; [a, b] = [b, a]; a * 10 + b", "let a, b; ({a, b} = {a: 3, b: 4}); a + b", "let o = {}; [o.x, o.y] = [1, 2]; o.x + o.y", "let a; [a = 9] = []; a", "let a, r; [a, ...r] = [1, 2, 3]; r.length",
  "let x; let v = ([x] = [5]); v.length + x", "let a, b; ({a, b: [b]} = {a: 1, b: [2]}); a + b", "let x; [x] = 5", "let x; ({x} = undefined)", "let a = {}; ({x: a.p} = {x: 'member'}); a.p",
  "let x, y; ({x = 1, y = x * 2} = {}); x + y", "let r; ({...r} = {m: 1}); r.m", "let a, b; [a, b] = 'xy'; a + b", "const c = 1; [c] = [2]", "({a = 1})", "let o = {a = 1}",
  "let arr = []; [arr[0], arr[1]] = [arr[1], 'v']; arr.join()",
  // Default parameters.
  "function f(a = 1) { return a; } f()", "function f(a = 1) { return a; } f(undefined)", "function f(a = 1) { return a; } f(null)", "function f(a, b = a * 2) { return b; } f(3)",
  "function f(a = 1, b) {} f.length", "function f(a, b = 1, c) {} f.length", "function f(a = 1) { var b = 2; return a + b; } f()", "let f = (a = 2) => a * a; f()", "let f = (a, b = a) => [a, b].join(); f(1)",
  "function f(cb = () => 'default') { return cb(); } f()", "function f(x = []) { x.push(1); return x.length; } f() + f()", "let n = 0; function f(a = ++n) { return a; } f(); f(); f(5) + n",
  "function f({a, b}) { return a + b; } f({a: 1, b: 2})", "function f({a, b} = {a: 5, b: 6}) { return a * b; } f()", "function f([a, b]) { return a + b; } f([1, 2])",
  "function f({a}) {} f()", "function f([a]) {} f()", "function f({a = 1} = {}) { return a; } f()", "function f({a}, b) { return a + b; } f.length", "function f(...[a, b]) { return a + b; } f(1, 2)",
  "let f = ({x, y}) => x + y; f({x: 1, y: 2})", "let f = ([a, b] = [1, 2]) => a + b; f()", "function f({a}) { let a; }", "function f(a, {a}) {}", "function f(a = 1, a) {}", "class A { m({x} = {x: 'mx'}) { return x; } } new A().m()", "let o = { m([a] = ['om']) { return a; } }; o.m()",
  "function f(a = 1, {b} = {b: a + 1}) { return a + b; } f()", "function f({a} = {}, b = 2) { return [a, b].join(); } f()",
  // Spread.
  "[...[1, 2], 3].join()", "[0, ...'ab'].join()", "[...[]].length", "let a = [1, 2]; let b = [...a]; b.push(3); a.length", "[...5]", "let o = {}; [...o]", "[...null]", "let u; [...u]",
  "Math.max(...[1, 5, 3])", "Math.max(...5)", "let o = {}; Math.max(...o)", "let u; Math.max(...u)", "new Array(...5)", "function f(a, b, c) { return a + b + c; } f(...[1, 2], 3)",
  "function f() { return this; } let o = {f}; o.f(...[]) === o", "let o = {m(...a) { return a.length + (this === o); }}; o.m(...[1, 2])", "new Array(...[3]).length", "class P { constructor(a, b) { this.s = a + b; } } new P(...[1, 2]).s",
  "let arr = [1, 2]; Math.min(...arr, ...arr, 0)", "let f = (...a) => a.length; f(...'abc')", "String.fromCharCode(...[104, 105])", "[].concat(...[[1], [2]]).join()",
  "let o = {a: 1, ...{b: 2}}; o.b", "let o = {...{a: 1}, a: 2}; o.a", "let o = {a: 2, ...{a: 1}}; o.a", "let o = {...null, ...undefined, ...5}; Object.keys(o).length", "let o = {...'hi'}; o[1]",
  "let o = {...[7, 8]}; o[1] + Object.keys(o).length", "let src = {get g() { return 'gv'; }}; let o = {...src}; Object.getOwnPropertyNames(o).join() + o.g", "let s = {x: 1}; let o = {...s}; o === s",
  "let p = Object.create({inh: 1}); p.own = 1; Object.keys({...p}).join()", "let o = {...{a: 1, b: 2}, c: 3}; Object.keys(o).join()", "let f = () => {}; Object.keys({...f}).length",
  "class B { constructor(...a) { this.n = a.length; } } class D extends B { constructor() { super(...[1, 2, 3]); } } new D().n", "let a = [1]; a.push(...[2, 3]); a.join()",
  // for...of.
  "let s = 0; for (const x of [1, 2, 3]) s += x; s", "let r = ''; for (const ch of 'héllo') r += ch + '.'; r", "let r = []; for (let [k, v] of [['a', 1], ['b', 2]]) r.push(k + v); r.join()",
  "let r = []; for (const {x} of [{x: 1}, {x: 2}]) r.push(x); r.join()", "let x; for (x of [1, 2]) {} x", "let o = {}; for (o.p of [1, 2]) {} o.p", "let r = []; for (var v of [1, 2]) r.push(v); v",
  "let fs = []; for (let x of [1, 2, 3]) fs.push(() => x); fs.map((f) => f()).join()", "let a = [1, 2]; let n = 0; for (const x of a) { if (n < 3) a.push(x); n++; } n",
  "let r = []; for (const x of [1, 2, 3, 4]) { if (x === 2) continue; if (x === 4) break; r.push(x); } r.join()", "let r = []; outer: for (const x of [1, 2]) { for (const y of [1, 2]) { if (y === 2) continue outer; r.push(x + '' + y); } } r.join()",
  "for (const x of 5) {}", "for (const x of {}) {}", "let o = {}; for (const x of o) {}", "for (const x of null) {}", "let u; for (const x of u) {}", "for (const x of true) {}",
  "for (const x of [1]) { x = 2; }", "let r = []; for (let x of [1, 2]) { let x = 5; r.push(x); } r.join()", "let r = ''; for (const [a, ...b] of ['xyz']) r = a + b.join(); r",
  "function f() { for (const x of [1, 2, 3]) { if (x === 2) return x; } } f()", "let r = []; for (const x of [1, 2]) try { r.push(x); } finally { r.push('f'); } r.join()",
  "let a = [1, 2, 3]; let r = []; for (const x of a) { r.push(x); a.pop(); } r.join()", "let r = 0; for (const x of []) r++; r", "for (const [a] of [5]) {}",
  // for...in.
  "let r = []; for (const k in {a: 1, b: 2}) r.push(k); r.join()", "let r = []; for (let k in [5, 6]) r.push(k); r.join()", "let r = []; for (const k in 'ab') r.push(k); r.join()",
  "let r = 0; for (const k in null) r++; for (const k in undefined) r++; for (const k in 5) r++; r", "let p = {inh: 1}; let o = Object.create(p); o.own = 2; let r = []; for (const k in o) r.push(k); r.join()",
  "let o = {b: 1, a: 2, 1: 'x', 0: 'y'}; let r = []; for (const k in o) r.push(k); r.join()", "let o = {a: 1, b: 2, c: 3}; let r = []; for (const k in o) { r.push(k); delete o.b; } r.join()",
  "let o = {a: 1}; let r = []; for (const k in o) { r.push(k); o.z = 1; } r.join()", "let r = []; for (const k in Math) r.push(k); r.length", "let o = {}; Object.defineProperty(o, 'h', {value: 1}); o.v = 2; let r = []; for (const k in o) r.push(k); r.join()",
  "let p = {x: 1}; let o = Object.create(p); Object.defineProperty(o, 'x', {value: 2, enumerable: false}); let r = []; for (const k in o) r.push(k); r.length", "let k; for (k in {z: 1}) {} k",
  "let o = {}; for (o.key in {q: 1}) {} o.key", "var r = []; for (var k in {a: 1}) r.push(k); k", "let r = []; for (const [a, b] in {xy: 1}) r.push(a + b); r.join()", "class C { m() {} } let r = []; for (const k in new C()) r.push(k); r.length",
  "let r = []; for (const k in [1, 2]) { if (k === '0') continue; r.push(k); } r.join()", "let fs = []; for (let k in {a: 1, b: 2}) fs.push(() => k); fs.map((f) => f()).join()",
  "let o = {a: 1, get g() { return 2; }}; let r = []; for (const k in o) r.push(k); r.join()",
  "for (const {a} of [null]) {}", "try { throw 5; } catch ([a]) {}", "let r = []; for (const {x, y = x} of [{x: 1}]) r.push(y); r.join()", "let y = 3; function f(a = {y: 1}.y) { return a; } f()",
  "function f(a = {b: 1}) { return a.b; } f()", "let k = 'q'; function f(o = {[k]: 2}) { return o.q; } f()",
  // More edges.
  "let log = []; let o = {get k() { log.push('get'); return undefined; }}; let {k = (log.push('default'), 1)} = o; log.join() + k",
  "let log = []; let key = () => (log.push('key'), 'a'); let {[key()]: v = (log.push('dflt'), 2)} = {}; log.join() + v",
  "let log = []; let [a = log.push('a'), b = log.push('b')] = [undefined, 0]; log.join() + a + b", "let {a: {b: [c = 3] = []} = {}} = {}; c", "const {x: {y} = {y: 'dflt'}} = {}; y",
  "let {length: l, 0: c} = 'str'; l + c", "let {a = 1, b = a} = {a: undefined, b: null}; b", "let a, b; a = [b] = [1]; a.length + b", "function swap(p) { let [a, b] = p; [a, b] = [b, a]; return a + b; } swap(['x', 'y'])",
  "let r = []; for (let [i, j] = [0, 3]; i < j; i++, j--) r.push(i + '' + j); r.join()", "Math.max(...[])", "[...'😀'].length", "let o = {...'ab'}; Object.keys(o).join()",
  "let a = [1, 2]; a.extra = 'e'; let r = []; for (const k in a) r.push(k); r.join()", "let o = {2: 'b', 1: 'a', x: 'x', 10: 'c'}; let r = []; for (const k in o) r.push(k); r.join()",
  "let r = []; for (const [a, b] of [[1, 2], [3, 4]]) { for (const c of [a, b]) { if (c === 3) break; r.push(c); } } r.join()", "class P { constructor(...a) { this.a = a; } } new P(...'xy').a.join()",
  "function f({a, ...r}) { return Object.keys(r).join(); } f({a: 1, b: 2, c: 3})", "function f({a}, b = a) { return b; } f({a: 4})", "function f(b = a, {a}) { return b; } f(undefined, {a: 1})",
  "function f(x, y = () => x) { x = 2; return y(); } f(1)", "(function (a, b = 2) {}).length", "((...args) => args.length).length", "function f(a, ...rest) {} f.length", "(({a}, [b], c = 1, d) => 0).length",
  "let f = ({a = 1} = {}, ...[b = 2]) => a + b; f()", "let [x = 1, y = x * 2, z = y * 2] = []; x + y + z", "let {a: aa = 'd'} = {}; aa", "let {a: [x] = [9]} = {}; x",
  "let arr = [1, 2, 3]; for (const v of arr) { arr[2] = 'changed'; } arr.join()", "let seen = []; let arr = [1, 2, 3]; for (const v of arr) { seen.push(v); arr[2] = 'c'; } seen.join()",
  "let r = []; for (const x of [[1, [2]]]) { const [a, [b]] = x; r.push(a + b); } r.join()", "let o = {a: 1}; let {a, ...r} = o; r.a === undefined && Object.keys(r).length === 0",
  "let {a, ...r} = {a: 1, 1: 'x', b: 2}; Object.keys(r).join()", "let k = 1; let {[k]: v, ...r} = ['p', 'q', 's']; v + Object.keys(r).join()",
  "function f(...args) { return args; } f(...[1, 2], ...'ab', 3).join()", "let args = [1, 2, 3]; function sum(a, b, c) { return a + b + c; } sum(...args) + sum(0, ...args.slice(1))",
  "let o = {f() { return this.v; }, v: 'this'}; o.f(...[])", "let o = {a: {b(...x) { return x.length; }}}; o.a.b(...[1], ...[2, 3])", "let o = {m() { return 'm'; }}; o['m'](...[])",
  "let r = []; let o = {x: 1, y: 2}; for (const k in o) for (const ch of k) r.push(ch); r.join()", "let n = 0; for (const x of 'abc') for (const y of 'de') n++; n",
  "let fs = []; for (const [i] of [[0], [1]]) fs.push(() => i); fs.map((f) => f()).join()", "let {a, b: {c} = {c: 'C'}} = {a: 'A'}; a + c",
  "let x, y; [x, y = x + 1] = [1]; y", "let o = {}; ({a: o.a = 'dd'} = {}); o.a", "let arr = []; ({a: arr[0]} = {a: 'idx'}); arr[0]", "let a; [a] = [[1, 2]]; a.length",
  "function f({a} = {}, [b] = [], ...c) { return [a, b, c.length].join(); } f(undefined, [2], 3, 4)", "let r = []; for (var [a, b] of [[1, 2]]) r.push(a + b); a + b",
  "let total = 0; for (const {n = 1} of [{}, {n: 2}, {n: undefined}]) total += n; total", "let r = []; for (const k in {a: 1, b: 2}) { if (k === 'a') continue; r.push(k); } r.join()",
  // Catch parameters.
  "let r; try { throw {code: 7}; } catch ({code}) { r = code; } r", "let r; try { throw [1, 2]; } catch ([a, b]) { r = a + b; } r", "try { throw null; } catch ({a}) {}",
  "let r; try { throw new Error('em'); } catch ({message}) { r = message; } r", "try { throw {}; } catch ({a}) { let a; }",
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
