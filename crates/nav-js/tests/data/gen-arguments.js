// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-arguments.js > tests/data/arguments.tsv
// Generates tests/data/arguments.tsv: the `arguments` object, with the
// harness of tests/data/gen-collections.js.
const util = require("util");
const vm = require("vm");

const cases = [
  "function f() { return arguments.length; } f(1, 2, 3)", "function f(a) { return [a, arguments[0], arguments[1], arguments.length]; } f(1, 2)",
  "function f() { return Object.prototype.toString.call(arguments); } f()", "function f() { return typeof arguments; } f()", "function f() { return Array.isArray(arguments); } f()",
  "function f() { return [...arguments]; } f(1, 2)", "function f() { let s = 0; for (const x of arguments) s += x; return s; } f(1, 2, 3)", "function f() { return Array.from(arguments); } f('a', 'b')",
  "function f() { return Array.prototype.slice.call(arguments, 1); } f(1, 2, 3)", "function f() { return [].join.call(arguments, '-'); } f(1, 2, 3)", "function f() { return arguments.callee === f; } f()",
  "function f() { const g = () => arguments[0]; return g(9); } f(5)", "function f(a, b = 2) { a = 10; return [arguments[0], arguments.length]; } f(1)", "function f() { arguments[0] = 'x'; return arguments[0]; } f(1)",
  "function f() { return JSON.stringify(arguments); } f(1, 'a')", "function f() { return Object.keys(arguments); } f(1, 2)", "function f() { return arguments.length; } f.apply(null, [1, 2, 3, 4])",
  "function f() { return arguments.length; } f.call(null)", "function outer() { return (function () { return arguments[0]; })('inner'); } outer('outer')", "class A { m() { return arguments.length; } } new A().m(1, 2)",
  "const o = { m() { return arguments[1]; } }; o.m(1, 'two')", "function f() { arguments.length = 1; return [...arguments]; } f(1, 2, 3)", "function f() { return arguments; } f(1, 'b')",
  "function sum() { return arguments.length ? arguments[0] + sum.apply(null, Array.prototype.slice.call(arguments, 1)) : 0; } sum(1, 2, 3, 4)", "function f() { return typeof arguments.length; } f()",
  "function f(...rest) { return [arguments.length, rest.length]; } f(1, 2)", "function f({ a }) { return arguments[0].a; } f({ a: 1 })", "function f() { return arguments[5]; } f(1)",
  "function f(a, b) { return arguments.length; } f(1)", "function f() { return 'length' in arguments && !Object.keys(arguments).includes('length'); } f(1)", "function f() { return Object.getPrototypeOf(arguments) === Object.prototype; } f()",
  "function f() { var arguments = 3; return arguments; } f(1)", "function f(arguments) { return arguments; } f(7)", "function f() { return [].indexOf.call(arguments, 'b'); } f('a', 'b')",
  "function f() { return Math.max.apply(Math, arguments); } f(3, 9, 2)", "function f() { const args = arguments; return () => args.length; } f(1, 2, 3)()", "function f() { 'use strict'; return arguments.length; } f(1, 2)",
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
