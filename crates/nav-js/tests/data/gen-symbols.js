// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-symbols.js > tests/data/symbols.tsv
// Generates tests/data/symbols.tsv: symbols as values, with the harness of
// tests/data/gen-collections.js.
const util = require("util");
const vm = require("vm");

const cases = [
  "typeof Symbol('a')", "Symbol('a').description", "Symbol().description", "Symbol('a').toString()", "String(Symbol('a'))", "Symbol(123).description", "Symbol({}).description", "Symbol(undefined).description",
  "Symbol(null).description", "Symbol('a') + ''", "Symbol('a') + 1", "`${Symbol('a')}`", "+Symbol('a')", "Symbol('a') * 2", "Symbol('a') < 1", "[Symbol('a')].join()", "Number(Symbol())", "parseInt(Symbol())",
  "isNaN(Symbol())", "Math.max(Symbol())", "!!Symbol()", "Symbol() ? 1 : 2", "const s = Symbol('x'); s === s", "Symbol('x') === Symbol('x')", "const s = Symbol(); s == s", "Symbol('a') == 'Symbol(a)'",
  "Symbol.for('k') === Symbol.for('k')", "Symbol.keyFor(Symbol.for('k'))", "Symbol.keyFor(Symbol('k'))", "Symbol.keyFor('x')", "Symbol.keyFor(1)", "Symbol.keyFor({})", "Symbol.for('k').description",
  "Symbol.for().description", "new Symbol()", "Symbol.length", "Symbol.name", "typeof Symbol", "Symbol.iterator === Symbol.iterator", "typeof Symbol.iterator", "Symbol.iterator.description",
  "Symbol.iterator.toString()", "Symbol.asyncIterator.description", "Symbol.toStringTag.description", "Symbol.keyFor(Symbol.iterator)", "Object.prototype.toString.call(Symbol())", "Symbol().constructor === Symbol",
  "Object.getPrototypeOf(Symbol()) === Symbol.prototype", "Symbol.prototype.toString.call(1)", "Symbol.prototype.valueOf.call('x')", "const s = Symbol(); s.valueOf() === s", "'use strict'; Symbol().x = 1",
  "const s = Symbol(); s.x = 1; s.x", "console.log(Symbol('a'), Symbol(), Symbol.iterator)", "console.log([Symbol('a'), {k: Symbol('b')}])", "JSON.stringify({a: Symbol(), b: [Symbol()], c: 1})", "JSON.stringify(Symbol())",
  "const m = new Map(); const a = Symbol(); m.set(a, 1); m.set(Symbol(), 2); [m.get(a), m.size, m.has(Symbol())]", "const s = Symbol(); new Set([s, s, Symbol()]).size", "const s = Symbol(); [1, s].indexOf(s)",
  "const s = Symbol(); [s].includes(s)", "const s = Symbol('a'); switch (s) { case s: 'hit'; } 'done'", "typeof Symbol.prototype.toString", "Object.keys(Symbol())", "Object.assign({}, Symbol())", "({...Symbol()})",
  "const s = Symbol('d'); [s.description, s.description.length]", "Symbol('a').hasOwnProperty('description')", "'description' in Symbol.prototype", "Object.getOwnPropertyNames(Symbol())",
  "let t; try { Symbol() + ''; } catch (e) { t = e instanceof TypeError; } t", "[Symbol.match, Symbol.replace, Symbol.search, Symbol.split, Symbol.species, Symbol.hasInstance, Symbol.isConcatSpreadable, Symbol.unscopables, Symbol.matchAll, Symbol.toPrimitive].map((s) => s.description).join()",
  "const s = Symbol('k'); const o = {}; o[s] = 1; o[s]", "const s = Symbol('k'); const o = {[s]: 2, a: 1}; [o[s], Object.keys(o).length]", "const s = Symbol(); const o = {[s]: 1}; s in o",
  "const s = Symbol(); const o = {}; [o.hasOwnProperty(s), (o[s] = 1, o.hasOwnProperty(s))]", "const s = Symbol(); const o = {[s]: 1}; delete o[s]; [s in o, o[s]]",
  "const s = Symbol('k'); const o = {[s]: 1, a: 2}; JSON.stringify(o)", "const s = Symbol('k'); const o = {[s]: 1, a: 2}; let k = []; for (const x in o) k.push(x); k",
  "const a = Symbol('a'), b = Symbol('b'); const o = {[b]: 1, x: 0, [a]: 2}; Object.getOwnPropertySymbols(o).map(String)", "Object.getOwnPropertySymbols({})", "Object.getOwnPropertySymbols(1)",
  "Object.getOwnPropertySymbols(null)", "Object.getOwnPropertySymbols('ab')", "const s = Symbol('h'); const o = {}; Object.defineProperty(o, s, {value: 1}); [o[s], Object.getOwnPropertySymbols(o).length]",
  "const s = Symbol('c'); const o = {[s]: 1}; const c = {...o}; c[s]", "const s = Symbol('c'); const o = {[s]: 1}; const c = Object.assign({}, o); c[s]",
  "const s = Symbol('c'); const o = {}; Object.defineProperty(o, s, {value: 1, enumerable: false}); ({...o})[s]", "const s = Symbol('r'); const o = {[s]: 1, a: 2}; const {[s]: x, ...rest} = o; [x, rest[s], rest.a]",
  
  "const s = Symbol('k'); console.log({[s]: 1, a: 2})", "const s = Symbol('k'); console.log([1, 2])", "const s = Symbol('v'); const o = {}; Object.defineProperty(o, s, {value: 1}); console.log(o)",
  "const s = Symbol('k'); const a = [1]; a[s] = 2; [a[s], a.length]", "const s = Symbol('k'); function f() {} f[s] = 3; f[s]",
  "({})[Symbol.iterator]", "({})[Symbol.toStringTag]", "(1)[Symbol.iterator]", "true[Symbol.iterator]", "(function () {})[Symbol.iterator]", 
  "const s = Symbol(); ({})[s]", "const s = Symbol(); [][s]",
  "const s = Symbol(); ''[s]", "const s = Symbol(); Math[s]", "const s = Symbol(); s in []", "Symbol() in 1", "null[Symbol('n')]", "const s = Symbol('k'); const o = {}; o[s] = 1; o[s] = 2; Object.getOwnPropertySymbols(o).length",
  "const s = Symbol('w'); 'use strict'; const o = {}; Object.defineProperty(o, s, {value: 1}); o[s] = 2; o[s]", "(() => { 'use strict'; const s = Symbol('w'); const o = {}; Object.defineProperty(o, s, {value: 1}); o[s] = 2; })()",
   "const s = Symbol(); const o = Object.create({[s]: 7}); [o[s], s in o, o.hasOwnProperty(s)]",
  "const s = Symbol('p'); const o = {}; o[s] = 1; Object.getOwnPropertyNames(o)", "const s = Symbol(); [Object.keys({[s]: 1}), Object.entries({[s]: 1}).length, Object.values({[s]: 1}).length]",
  "typeof Symbol.dispose", "Symbol.asyncDispose.description",
  "new Map(Symbol('a'))", "new Set(Symbol())", "Array.from(Symbol())",
  "for (const x of Symbol('q')) {}", "const s = Symbol(); for (const x of s) {}", "[...Symbol('q')]", "const [a] = Symbol();", 
  "console.log('%s %d %i %f', Symbol('a'), Symbol('b'), Symbol('c'), Symbol('d'))", "console.log('%o %O %j', Symbol('a'), Symbol('b'), Symbol('c'))",
  "const d = Symbol.for('d'); Object.defineProperties({}, {[d]: {value: 1}})[d]", "console.log(Symbol('a\\nb'), [Symbol(\"x'y\")], {[Symbol(\"a'b\")]: 1})",
  "function f() { return 1; } for (const x of f()) {}", "function f() { return 1; } [...f()]", "function f() { return 1; } const [a] = f();", "const o = {m() { return 2; }}; for (const x of o.m()) {}",
  "const [a] = 1;", "const s = Symbol(); const [a] = s;", "[...parseInt('1')]", "new Map(1)", "new Set(true)", "function f() { return 1; } let a; [a] = f();", "function f() { return 1; } Math.max(...f())",
  "function f() { return 1; } function h([a]) {} h(f());", "function f() { return 1; } for (const [a] of [f()]) {}", "const o = {m() { return 2; }}; [...o['m']()]", "function f() { return 1; } const [a] = new f();",
  "function f() { return {}; } for (const x of f().y) {}", "const o = {n: {k() { return 3; }}}; for (const x of o.n.k()) {}", "const o = {n: {k() { return 3; }}}; [...o.n.k()]",
  "const o = {m() { return 2; }}; const [a] = o.m();", "const o = {m() { return 2; }}; const [a] = o['m']();", "function f() { return 1; } let [a] = f(1);", "function f() { return 1; } var [a] = f();",
  "function f() { return 1; } const [a, b] = f();", "function f() { return 1; } const [a = 1] = f();", "function f() { return 1; } const [...a] = f();", "function f() { return 1; } for (const x of new f()) {}",
  "function f() { return 1; } [...new f()]", "for (const x of Symbol.for('a')) {}", "const [a] = Symbol.for('a');", "const o = {n: {k() { return 3; }}}; const [a] = o.n.k(1);",
  "function f() { return 1; } const [a] = f?.();", "function f() { return 1; } for (const x of f(1, 2)) {}", "console.log('%j|%j|%j|%j|%j|%j|%j', 'x', 1, -0, NaN, null, true, undefined)",
  "function f() { return () => 1; } for (const x of f()()) {}", "function f() { return {y() { return 1; }}; } [...f().y()]", "function f() { return 1; } [...f().y]", "const o = {p: {}}; [...o.p.q]",
  "[][Symbol.iterator] === [].values", "Array.prototype[Symbol.iterator] === Array.prototype.values", "Array.prototype[Symbol.iterator].name", "''[Symbol.iterator].name", "String.prototype[Symbol.iterator].length",
  "typeof 'ab'[Symbol.iterator]", "[...'ab'[Symbol.iterator]()]", "const it = [1, 2][Symbol.iterator](); [it.next().value, it.next().value, it.next().done]", "new Map()[Symbol.iterator] === Map.prototype.entries",
  "new Set()[Symbol.iterator] === Set.prototype.values", "const it = [1].values(); it[Symbol.iterator]() === it", "[].values()[Symbol.toStringTag]", "new Map()[Symbol.toStringTag]", "new Set().values()[Symbol.toStringTag]",
  "Math[Symbol.toStringTag]", "JSON[Symbol.toStringTag]", "Promise.resolve()[Symbol.toStringTag]", "Symbol()[Symbol.toStringTag]", "Symbol.iterator in []", "Symbol.iterator in {}", "[].hasOwnProperty(Symbol.iterator)",
  "Array.prototype.hasOwnProperty(Symbol.iterator)", "(function () { return arguments[Symbol.iterator] === [].values; })()", "(function () { return arguments.hasOwnProperty(Symbol.iterator); })()",
  "String.prototype[Symbol.iterator].call(null)", "String.prototype[Symbol.iterator].call(undefined)", "typeof Map.prototype[Symbol.iterator]", "[][Symbol.toStringTag]", "[][Symbol.isConcatSpreadable]", "(1)[Symbol.toPrimitive]",
  "Object.prototype[Symbol.toStringTag]", "Function.prototype.toString.call(''[Symbol.iterator])", "console.log(''[Symbol.iterator], [].values()[Symbol.iterator], [][Symbol.iterator])",
  "new Set([1])[Symbol.iterator]().next().value", "const m = new Map([[1, 2]]); [...m[Symbol.iterator]()]", "Object.prototype.toString.call('x'[Symbol.iterator]())", "const it = 'a'[Symbol.iterator](); [it.next().value, it.next().done]",
  "[].values()[Symbol.iterator] === new Map().keys()[Symbol.iterator]", "Symbol.toStringTag in new Map()", "Symbol.iterator in 'x'.matchAll(/x/g)", "'x'.matchAll(/x/g)[Symbol.toStringTag]", "new Error()[Symbol.toStringTag]",
  "const s = Symbol(); [s in [], s in new Map(), s in Math]", "delete Math[Symbol('q')]", "const f = [][Symbol.iterator]; [...f.call([3, 4])]",
  "const s = Symbol('m'); const o = {[s]() { return 6; }}; [o[s](), o[s].name]", "const o = {['a' + 'b']() {}}; o.ab.name", "const s = Symbol('g'); const o = {get [s]() { return 5; }}; o[s]",
  "const s = Symbol(); const o = {[s]() {}}; o[s].name", "const o = {[1]: function () {}}; o[1].name", "const o = {[Symbol('x')]: () => 1}; Object.getOwnPropertySymbols(o).map((k) => o[k].name)",
  "let i = 0; const o = {[i++]: i, [i++]() { return i; }}; [o[0], o[1](), Object.keys(o)]", "const o = {[{toString() { return 'k'; }}]() {}}; o.k.name", "console.log({[Symbol('q')]() {}, [Symbol('r')]: function () {}})",
  "const o = {[(() => { throw new Error('x'); })()]() {}}", "const k = 'n'; const o = {set [k](v) { this.v = v; }}; o.n = 3; o.v", "const k = 'f'; const o = {[k]: function named() {}}; o.f.name",
  "const k = 'a'; const o = {async [k]() { return 1; }}; o.a.name", "const k = 'b'; const o = {[k]() { return this === o; }}; o.b()", "const o = {['x']: function () {}, ['y']() {}}; [o.x.name, o.y.name, String(o.y).slice(0, 6)]",
  "(() => { 'use strict'; const s = Symbol('g'); const o = {get [s]() { return 1; }}; o[s] = 2; })()",
  "const o = {}; o[Symbol.dispose] = function () { return 1; }; o[Symbol.dispose]()", "const o = {[Symbol.asyncIterator]() { return 2; }}; o[Symbol.asyncIterator]()",
  "const o = {}; Object.defineProperty(o, Symbol.asyncDispose, {value: 3}); o[Symbol.asyncDispose]", "const o = {[Symbol.unscopables]: {a: true}}; Object.getOwnPropertySymbols(o).length",
  "function F() {} F.prototype[Symbol.dispose] = function () {}; typeof new F()[Symbol.dispose]",
  "+Symbol.prototype", "`${Object.create(Symbol.prototype)}`", "const o = Object.create(Symbol.prototype); o.valueOf = () => 1; o * 2", "[Symbol.prototype].join()",
  "Math.abs(Symbol.prototype)", "Map.prototype.get.call(Symbol('a b'))", "Set.prototype.has.call(Symbol.iterator)",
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
