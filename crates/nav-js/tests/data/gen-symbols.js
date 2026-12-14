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
