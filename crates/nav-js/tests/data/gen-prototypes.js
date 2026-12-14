// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-prototypes.js > tests/data/prototypes.tsv
// Generates tests/data/prototypes.tsv: getters, setters, prototype chains,
// `Object.create`, `__proto__`, `Object.defineProperty` and computed keys,
// run by Node.js in a fresh realm each. Columns as in
// tests/data/library.tsv.
const util = require("util");
const vm = require("vm");
const cases = [
  // Object.getOwnPropertyDescriptor.
  "JSON.stringify(Object.getOwnPropertyDescriptor({a: 1}, 'a'))", "Object.getOwnPropertyDescriptor({a: 1}, 'b')", "JSON.stringify(Object.getOwnPropertyDescriptor([5], 0))",
  "JSON.stringify(Object.getOwnPropertyDescriptor([5, 6], 'length'))", "JSON.stringify(Object.getOwnPropertyDescriptor('ab', 1))", "JSON.stringify(Object.getOwnPropertyDescriptor('ab', 'length'))",
  "Object.getOwnPropertyDescriptor('ab', 2)", "Object.getOwnPropertyDescriptor(1, 'x')", "Object.getOwnPropertyDescriptor(null, 'x')", "Object.getOwnPropertyDescriptor(undefined)",
  "const o = {get g() { return 1; }}; const d = Object.getOwnPropertyDescriptor(o, 'g'); [typeof d.get, d.set, d.enumerable, d.configurable, Object.keys(d).join()]",
  "const o = {set s(v) {}}; const d = Object.getOwnPropertyDescriptor(o, 's'); [d.get, typeof d.set, Object.keys(d).join()]",
  "const o = {}; Object.defineProperty(o, 'x', {value: 2}); JSON.stringify(Object.getOwnPropertyDescriptor(o, 'x'))",
  "function f(a, b) {} JSON.stringify([Object.getOwnPropertyDescriptor(f, 'length'), Object.getOwnPropertyDescriptor(f, 'name')])",
  "function f() {} const d = Object.getOwnPropertyDescriptor(f, 'prototype'); [d.value === f.prototype, d.writable, d.enumerable, d.configurable]",
  "const f = () => 1; [Object.getOwnPropertyDescriptor(f, 'prototype'), JSON.stringify(Object.getOwnPropertyDescriptor(f, 'name'))]",
  "class A {} const d = Object.getOwnPropertyDescriptor(A, 'prototype'); [d.writable, d.enumerable, d.configurable]", "class A { static m() {} } JSON.stringify(Object.keys(Object.getOwnPropertyDescriptor(A, 'm')))",
  "function f() {} const g = f.bind(null); JSON.stringify([Object.getOwnPropertyDescriptor(g, 'name'), Object.getOwnPropertyDescriptor(g, 'prototype')])",
  "const s = Symbol('k'); const o = {[s]: 3}; JSON.stringify(Object.getOwnPropertyDescriptor(o, s))", "Object.getOwnPropertyDescriptor({a: 1}, {toString() { return 'a'; }}).value",
  "Object.getOwnPropertyDescriptor(Object.create({a: 1}), 'a')", "const e = new Error('m'); JSON.stringify(Object.getOwnPropertyDescriptor(e, 'message'))", "(function () { return JSON.stringify([0, 'length'].map((k) => Object.getOwnPropertyDescriptor(arguments, k))); })(1)", "(function () { const d = Object.getOwnPropertyDescriptor(arguments, 'callee'); return [typeof d.value, d.writable, d.enumerable, d.configurable]; })()", "const d = Object.getOwnPropertyDescriptor(new Error('x'), 'stack'); [typeof d.get, typeof d.set, d.enumerable, d.configurable, d.get.name]",
  // Changing the prototype of a function.
  "function A() {} A.s = 1; function B() {} Object.setPrototypeOf(B, A); [B.s, Object.getPrototypeOf(B) === A, typeof B.call]",
  "function B() {} Object.setPrototypeOf(B, {x: 2}); [B.x, typeof B.call, B instanceof Function]", "function B() {} Object.setPrototypeOf(B, null); [typeof B.call, Object.getPrototypeOf(B)]",
  "function B() {} Object.setPrototypeOf(B, Function.prototype); [typeof B.call, Object.getPrototypeOf(B) === Function.prototype]",
  "function A() {} function B() {} B.__proto__ = A; Object.getPrototypeOf(B) === A", "function A() {} Object.setPrototypeOf(A, A)",
  "function A() {} function B() {} Object.setPrototypeOf(B, A); Object.setPrototypeOf(A, B)", "function A() {} A.k = 3; function B() {} Object.setPrototypeOf(B, A); const g = B.bind(null); [Object.getPrototypeOf(g) === A, g.k]",
  "class A {} class B extends A {} const g = B.bind(null); Object.getPrototypeOf(g) === A", "function B() {} Object.setPrototypeOf(B, Object.prototype); [typeof B.call, Object.getPrototypeOf(B) === Object.prototype, B.hasOwnProperty('x')]",
  // Accessors in literals.
  "let o = {get x() { return 41 + 1; }}; o.x", "let n = 0; let o = {get x() { return ++n; }}; o.x + o.x + n", "let o = {v: 2, get double() { return this.v * 2; }}; o.double",
  "let log = ''; let o = {set x(v) { log += v; }}; o.x = 5; o.x = 'a'; log", "let o = {set x(v) {}}; o.x", "let o = {get x() { return 1; }}; o.x = 9; o.x",
  "'use strict'; let o = {get x() { return 1; }}; o.x = 9", "let o = {_v: 1, get v() { return this._v; }, set v(n) { this._v = n * 10; }}; o.v = 3; o.v + '|' + o._v",
  "let o = {get a() { return 1; }, b: 2}; Object.keys(o).join()", "let o = {get a() { return 1; }}; JSON.stringify(o)", "let o = {get x() { return 1; }, set x(v) {}}; typeof o.x",
  "let o = {get x() { return 1; }, x: 2}; o.x", "let o = {x: 2, get x() { return 1; }}; o.x", "let o = {get x() { return 1; }, set x(v) { this.y = v; }}; o.x = 4; o.y + o.x",
  "let o = {get 1() { return 'one'; }}; o[1]", "let o = {get() { return 'm'; }}; o.get()", "let o = {set: 5, get: 6}; o.set + o.get",
  "let g = {get x() { return this; }}; g.x === g",
  "let o = {get x() { return 1; }}; console.log(o)", "let o = {set x(v) {}}; console.log(o)", "let o = {get x() { return 1; }, set x(v) {}}; console.log(o)",
  "let o = {get x() { return [1, 2]; }}; o.x.length", "let calls = 0; let o = {get x() { calls++; return 1; }}; o.x += 1; calls",
  "let o = {get x() { return 1; }}; 'x' in o", "let o = {get x() { return 1; }}; o.hasOwnProperty('x')", "let o = {get x() { return 1; }}; delete o.x; o.x",
  // Object.create and chains.
  "let p = {greet() { return 'hi ' + this.name; }}; let o = Object.create(p); o.name = 'Ann'; o.greet()", "let p = {a: 1}; let o = Object.create(p); o.a + '|' + o.hasOwnProperty('a') + '|' + ('a' in o)",
  "let p = {a: 1}; let o = Object.create(p); o.a = 2; p.a + '|' + o.a", "let p = {a: 1}; let o = Object.create(p); p.a = 5; o.a", "let p = {a: 1}; let o = Object.create(p); Object.keys(o).length",
  "let p = {a: 1}; let o = Object.create(p); JSON.stringify(o)", "let a = {x: 'a'}; let b = Object.create(a); let c = Object.create(b); c.x + (Object.getPrototypeOf(c) === b) + (Object.getPrototypeOf(b) === a)",
  "let o = Object.create(null); o.x = 1; Object.keys(o).join() + '|' + ('toString' in o)", "let o = Object.create(null); typeof o.toString", "let o = Object.create(null); o + ''",
  "let o = Object.create(null); console.log(o)", "let o = Object.create(null); o.a = 1; console.log(o)", "Object.create(5)", "Object.create()",
  "Object.getPrototypeOf({}) === Object.prototype", "Object.getPrototypeOf([]) === Array.prototype", "Object.getPrototypeOf(() => 1) === Function.prototype",
  "Object.getPrototypeOf('s') === String.prototype", "Object.getPrototypeOf(Object.prototype)", "Object.getPrototypeOf(null)", "Object.getPrototypeOf(Array.prototype) === Object.prototype",
  "let o = {}; let p = {m: 1}; Object.setPrototypeOf(o, p) === o && o.m", "let o = {}; Object.setPrototypeOf(o, null); typeof o.hasOwnProperty",
  "let a = {}; let b = Object.create(a); Object.setPrototypeOf(a, b)", "let o = {}; Object.setPrototypeOf(o, 5)", "Object.setPrototypeOf(null, {})", "Object.setPrototypeOf(5, {})",
  "let p = {get v() { return this.k * 2; }}; let o = Object.create(p); o.k = 21; o.v", "let log = []; let p = {set v(x) { log.push(x); }}; let o = Object.create(p); o.v = 3; log.join() + '|' + o.hasOwnProperty('v')",
  "let p = {get v() { return 1; }}; let o = Object.create(p); o.v = 2; o.v + '|' + o.hasOwnProperty('v')", "'use strict'; let p = {get v() { return 1; }}; let o = Object.create(p); o.v = 2",
  "let p = {}; Object.defineProperty(p, 'r', {value: 1}); let o = Object.create(p); o.r = 2; o.r + '|' + o.hasOwnProperty('r')",
  "let o = Object.create({x: 1}); for (let i = 0; i < 2; i++) o.x += 1; o.x",
  // __proto__.
  "let p = {a: 1}; let o = {__proto__: p, b: 2}; o.a + o.b + '|' + Object.keys(o).join()", "let o = {__proto__: null}; typeof o.toString", "let o = {__proto__: 5}; typeof o.toString",
  "let o = {'__proto__': {z: 1}}; o.z", "let p = {z: 1}; let o = {['__proto__']: p}; o.z + '|' + Object.keys(o).join()", "let __proto__ = {z: 1}; let o = {__proto__}; o.z + '|' + Object.keys(o).join()",
  "let o = {}; o.__proto__ === Object.prototype", "let o = {}; let p = {q: 2}; o.__proto__ = p; o.q", "let o = {}; o.__proto__ = 5; Object.getPrototypeOf(o) === Object.prototype",
  "[].__proto__ === Array.prototype", "let o = {__proto__: {a: 1}, __proto__: {}}", "'__proto__' in {}",
  // Functions' prototypes.
  "function F() {} typeof F.prototype + '|' + (F.prototype.constructor === F)", "function F() {} F.prototype.hi = function () { return 'hi'; }; let o = Object.create(F.prototype); o.hi()",
  "function F() {} Object.keys(F.prototype).length", "function F() {} F.prototype === F.prototype", "let f = () => 1; f.prototype", "let o = {m() {}}; o.m.prototype",
  "function F() {} F.prototype = {x: 1}; Object.create(F.prototype).x", "function F() {} JSON.stringify(F.prototype)", "function F() {} F.hasOwnProperty('prototype')",
  "let f = function () {}; f.prototype.constructor.name", "function F() {} console.log(Object.create(F.prototype))", "function Point() {} let p = Object.create(Point.prototype); p.x = 1; console.log(p)",
  // defineProperty and own names.
  "let o = {}; Object.defineProperty(o, 'x', {value: 1}); o.x + '|' + Object.keys(o).length + '|' + JSON.stringify(o)", "let o = {}; Object.defineProperty(o, 'x', {value: 1}); o.x = 2; o.x",
  "'use strict'; let o = {}; Object.defineProperty(o, 'x', {value: 1}); o.x = 2", "let o = {}; Object.defineProperty(o, 'x', {value: 1, writable: true, enumerable: true}); o.x = 2; o.x + '|' + Object.keys(o).join()",
  "let o = {}; Object.defineProperty(o, 'x', {get() { return 'g'; }, enumerable: true}); o.x + JSON.stringify(o)", "let o = {}; Object.defineProperty(o, 'x', {value: 1}); delete o.x",
  "'use strict'; let o = {}; Object.defineProperty(o, 'x', {value: 1}); delete o.x", "let o = {}; Object.defineProperty(o, 'x', {value: 1, configurable: true}); delete o.x; 'x' in o",
  "let o = {}; Object.defineProperty(o, 'x', {get: 5})", "let o = {}; Object.defineProperty(o, 'x', {get() {}, value: 1})", "Object.defineProperty(1, 'x', {})", "let o = {}; Object.defineProperty(o, 'x', 5)",
  "let o = {}; Object.defineProperty(o, 'x', {value: 1}) === o", "let o = {a: 1}; Object.defineProperty(o, 'b', {value: 2}); Object.getOwnPropertyNames(o).join()", "Object.getOwnPropertyNames([1, 2]).join()",
  "Object.getOwnPropertyNames('ab').join()", "let o = {}; Object.defineProperty(o, 'h', {value: 1}); console.log(o)", "let o = {}; Object.defineProperty(o, 'x', {value: 1}); o.hasOwnProperty('x') + '|' + ('x' in o)",
  // Computed keys and shadowing.
  "let k = 'dyn'; let o = {[k]: 1, [k + 2]: 2}; Object.keys(o).join()", "let o = {['b']: 1, [1]: 2, a: 3, [0]: 4}; Object.keys(o).join()", "let i = 0; let o = {[i++]: i, [i++]: i}; JSON.stringify(o)",
  "let o = {[{}]: 1}; Object.keys(o)[0]", "let o = {a: 1, ['a']: 2}; o.a", "let o = {}; o.toString = () => 'mine'; o.toString()", "let o = {hasOwnProperty: 5}; typeof o.hasOwnProperty",
  "let a = [1]; a.push = () => 'shadow'; a.push(2) + a.length", "let o = {valueOf() { return 1; }}; typeof o.valueOf", "let o = {constructor: 'c'}; o.constructor",
  "let f = () => 1; f.call = () => 'mine'; f.call()", "Math.max = 5; typeof Math.max", "let o = {}; o['__proto__'] = {k: 1}; o.k",
  // Unprovided built-ins.
  "typeof Math.clz32 + Math.clz32(1) + Math.imul(3, 4)", "Object.keys(Object).length",
];
const render = v => Array.isArray(v) ? "[" + v.map(renderValue).join(", ") + "]"
  : "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
const renderFunction = f => f.name ? `[Function: ${f.name}]` : "[Function (anonymous)]";
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : typeof x === "function" ? renderFunction(x) : (x !== null && typeof x === "object" ? render(x) : String(x));
const show = v => typeof v === "string" ? JSON.stringify(v) : typeof v === "function" ? renderFunction(v) : (v !== null && typeof v === "object" ? render(v) : String(v));
const lines = [];
for (const source of cases) {
  const logged = [];
  const log = (...args) => { logged.push("log\t" + util.format(...args)); };
  let result;
  try { result = "ok\t" + show(new vm.Script(source).runInNewContext({ console: { log } })); }
  catch (e) {
    if (e instanceof Error || (e && /Error$/.test(e.constructor && e.constructor.name))) {
      result = e.constructor.name === "SyntaxError" ? "error\tSyntax\t" + e.message : "error\tUncaught\t" + e.constructor.name + ": " + e.message;
    } else result = "error\tUncaught\t" + String(e);
  }
  lines.push(JSON.stringify(source) + "\t" + JSON.stringify([...logged, result].join("\n")));
}
process.stdout.write(lines.join("\n") + "\n");
