// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-exceptions.js > tests/data/exceptions.tsv
// Generates tests/data/exceptions.tsv: `throw`, `try`, `catch`, `finally`,
// the error constructors, `new` and `instanceof`, run by Node.js in a fresh
// realm each. Columns as in tests/data/library.tsv; an uncaught error object
// is shown as `Error.prototype.toString` shows it, another value as its
// string, and only the kind of a syntax error is compared. The frames of a
// logged stack, which name Node.js's own functions, become one
// `at <anonymous>` line, the one the engine writes.
const util = require("util");
const vm = require("vm");

const cases = [
  // Throwing and catching values.
  "let r; try { throw 1; } catch (e) { r = e + 1; } r", "let r; try { throw 'boom'; } catch (e) { r = e; } r", "let r; try { throw null; } catch (e) { r = e; } r",
  "let r; try { throw undefined; } catch (e) { r = typeof e; } r", "let r; try { throw {a: 1}; } catch (e) { r = e.a; } r", "let r; try { throw [1, 2]; } catch (e) { r = e.length; } r",
  "let r; try { throw () => 7; } catch (e) { r = e(); } r", "let o = {k: 1}; let r; try { throw o; } catch (e) { r = e === o; } r", "let r = 'none'; try { r = 'body'; } catch (e) { r = 'catch'; } r",
  "let r; try { throw 1; } catch { r = 'no binding'; } r", "let r = 0; try { r = 1; throw 2; r = 3; } catch (e) { r += e * 10; } r",
  "throw 1", "throw 'plain text'", "throw {a: 1}", "throw [1, 2]", "throw null", "throw undefined", "throw true", "throw 1.5", "throw -0",
  "throw new Error('top')", "throw new TypeError('typed')", "throw new RangeError('range')", "throw Error('no new')", "throw new Error()", "throw new Error('')",
  "console.log('before'); throw new Error('after log')", "let o = {}; o.self = o; throw o", "throw new SyntaxError('mine')", "throw new ReferenceError('ref')",
  "throw new EvalError('ev')", "throw new URIError('uri')",
  // Errors the engine raises.
  "let r; try { null.x; } catch (e) { r = e instanceof TypeError; } r", "let r; try { null.x; } catch (e) { r = e.message; } r", "let r; try { undefined.f(); } catch (e) { r = e.name; } r",
  "let r; try { missing; } catch (e) { r = e.name + '|' + e.message; } r", "let r; try { missing; } catch (e) { r = e instanceof ReferenceError; } r", "let r; try { new Array(-1); } catch (e) { r = String(e); } r",
  "let r; try { JSON.parse('{bad'); } catch (e) { r = e.name; } r", "let r; try { (5)(); } catch (e) { r = e.message; } r", "let r; let f = 3; try { f(); } catch (e) { r = e.message; } r",
  "let r; try { const c = 1; c = 2; } catch (e) { r = String(e); } r", "let r; try { x; let x = 1; } catch (e) { r = String(e); } r", "let r; try { 'abc'.repeat(-1); } catch (e) { r = String(e); } r",
  "let r; try { (1).toFixed(200); } catch (e) { r = String(e); } r", "let r; try { [].reduce((a, b) => a); } catch (e) { r = String(e); } r",
  "let r; try { Object.defineProperty(1, 'x', {}); } catch (e) { r = String(e); } r", "let r; try { ({}) instanceof 5; } catch (e) { r = String(e); } r",
  "let r; try { let o = Object.create(null); '' + o; } catch (e) { r = String(e); } r", "let r; try { notDefinedAnywhere; } catch (e) { r = e.name; } r",
  "let log = []; function f() { log.push('f'); return 1; } const c = 1; try { c = f(); } catch (e) { log.push(String(e)); } log.join()",
  "let log = []; function f() { log.push('f'); return 1; } const c = 1; try { c += f(); } catch (e) { log.push(String(e)); } log.join()",
  "let r; try { x = 1; let x; } catch (e) { r = String(e); } r", "let r; try { x += 1; let x; } catch (e) { r = String(e); } r", "let r; try { typeof x; let x; } catch (e) { r = String(e); } r",
  "let r; try { x++; let x = 1; } catch (e) { r = String(e); } r", "const c = 1; c++", "const c = 1; c = 2", "if (false) { y; } let y = 2; y", "x; let x = 1;",
  "let r; function f() { return z; } try { f(); } catch (e) { r = String(e); } let z = 1; r", "let r; function f() { z = 5; } try { f(); } catch (e) { r = String(e); } let z = 1; r",
  "const k = 1; function f() { k = 2; } let r; try { f(); } catch (e) { r = String(e); } r + k",
  "let e = null; try { null.x; } catch (err) { e = err; } Object.getPrototypeOf(e) === TypeError.prototype",
  "let e; try { null.x; } catch (err) { e = err; } e.constructor === TypeError",
  // Error objects.
  "let e = new Error('m'); [e.name, e.message, String(e)].join('|')", "let e = new TypeError('t'); [e instanceof TypeError, e instanceof Error, e instanceof RangeError].join()",
  "new Error('x').toString()", "new Error().toString()", "new Error('').toString()", "String(new RangeError('r'))", "'' + new Error('concat')", "`${new TypeError('tpl')}`",
  "[new Error('a'), new TypeError('b')].join(' / ')", "new Error(5).message", "typeof new Error(5).message", "new Error(undefined).message === ''", "Object.keys(new Error('x')).length",
  "Object.getOwnPropertyNames(new Error('x')).join()", "Object.getOwnPropertyNames(new Error()).join()", "'message' in new Error()", "new Error().hasOwnProperty('message')",
  "new Error('x').hasOwnProperty('message')", "new Error('m', {cause: 'c'}).cause", "'cause' in new Error('m', {})", "new Error('m', {cause: undefined}).hasOwnProperty('cause')",
  "Object.getOwnPropertyNames(new Error('m', {cause: 1})).join()", "Object.prototype.toString.call(new Error('x'))", "Object.prototype.toString.call(Error.prototype)",
  "Object.prototype.toString.call(Object.create(Error.prototype))", "typeof Error", "Error.name", "TypeError.name", "Error.length", "TypeError.length", "Error.prototype.name",
  "TypeError.prototype.name", "Error.prototype.message === ''", "Object.getPrototypeOf(TypeError.prototype) === Error.prototype", "Object.getPrototypeOf(TypeError) === Error",
  "TypeError.prototype.constructor === TypeError", "Error.prototype.toString === TypeError.prototype.toString", "TypeError.prototype.hasOwnProperty('toString')", "String(Error.prototype)",
  "String(TypeError.prototype)", "Error.prototype.toString.call({name: 'N', message: 'M'})", "Error.prototype.toString.call({})", "Error.prototype.toString.call({name: '', message: 'only'})",
  "Error.prototype.toString.call({name: 'only'})", "let r; try { Error.prototype.toString.call(1); } catch (e) { r = String(e); } r",
  "let e = new Error('x'); e.name = 'Custom'; String(e)", "let e = new Error('x'); e.message = 'changed'; String(e)", "let e = new TypeError('t'); e.name", "typeof new Error('x').stack",
  "new Error('first').stack.split('\\n')[0]", "new TypeError('t').stack.split('\\n')[0]", "let e = new Error('x'); e.extra = 1; Object.keys(e).join()",
  "let e = TypeError('call'); e instanceof TypeError", "new Error('x') instanceof Object", "new Error('x').constructor === Error",
  "let e = Object.create(Error.prototype); [e instanceof Error, String(e)].join()", "let e = Object.create(TypeError.prototype); String(e)",
  "function MyError(m) { this.message = m; } MyError.prototype = Object.create(Error.prototype); MyError.prototype.name = 'MyError'; let e = new MyError('mine'); [String(e), e instanceof Error, e instanceof MyError].join()",
  "function MyError(m) { this.message = m; } MyError.prototype = Object.create(Error.prototype); MyError.prototype.name = 'MyError'; throw new MyError('thrown')",
  "let e = new Error('x'); e.toString = () => 'own'; [e.toString()].join()",
  // Logging errors.
  "console.log(new Error('x'))", "try { null.x; } catch (e) { console.log(e); }", "let e = new Error('x'); e.code = 5; console.log(e)", "console.log({e: new Error('in')})",
  "console.log([new TypeError('t')])", "let e = new Error('x'); e.name = 'Custom'; console.log(e)", "console.log(new Error())", "let e = new Error('x'); e.stack = 'custom stack'; console.log(e)",
  "let e = Object.create(Error.prototype); console.log(e)", "let e = new Error('m', {cause: 'c'}); console.log(e)", "console.log({a: 1, err: new RangeError('r'), b: [1]})",
  "let e = new Error('x'); delete e.stack; console.log(e)", "console.log(new Error('multi\nline'))", "let e = new Error('x'); e.message = 'other'; console.log(e)",
  "let e = new TypeError('x'); Object.setPrototypeOf(e, null); console.log(e)", "let e = new Error('x'); e.name = 'MyError'; console.log(e)", "let e = new Error('x'); e.name = 'NotAnError'; console.log(e)",
  "function MyError(m) { this.message = m; } MyError.prototype = Object.create(Error.prototype); MyError.prototype.constructor = MyError; console.log(new MyError('mine'))",
  "let e = new Error('x'); e.cause = {deep: [1, 2]}; console.log(e)", "console.log('%s!', new Error('fmt'))", "console.log('pre', new Error('two'), 'post')", "console.log(Error.prototype)",
  "let e = new Error('y'); e.name = 'Late'; e.message = 'changed'; e.stack.split('\n')[0]", "let g = new Error('z'); g.stack; g.name = 'After'; g.stack.split('\n')[0]",
  "let h = new Error('w'); h.stack = 5; h.stack", "Object.getOwnPropertyNames(new Error('x')).join()", "Object.keys(new Error('x')).join()", "JSON.stringify(new Error('x'))",
  "[].constructor === Array", "({}).constructor === Object", "(5).constructor === Number", "'s'.constructor === String", "(() => 1).constructor === Function", "true.constructor.name",
  "Object.prototype.constructor === Object", "Array.prototype.constructor === Array", "function P() {} console.log(new P())", "let o = Object.create({constructor: function Foo() {}}); console.log(o)",
  "function P() {} let o = Object.create(P.prototype); console.log(o)", "console.log(Object.create(Array.prototype))",
  // finally.
  "let log = []; try { log.push('t'); } finally { log.push('f'); } log.join()", "let log = []; try { try { throw 1; } finally { log.push('f'); } } catch (e) { log.push('c' + e); } log.join()",
  "let log = []; function f() { try { return 'r'; } finally { log.push('f'); } } f() + log.join()", "function f() { try { return 1; } finally { return 2; } } f()",
  "function f() { try { throw 1; } finally { return 'swallowed'; } } f()", "function f() { try { throw 1; } catch (e) { return 'c'; } finally { console.log('fin'); } } f()",
  "function f() { try { throw 1; } catch (e) { throw 2; } finally { console.log('fin'); } } let r; try { f(); } catch (e) { r = e; } r",
  "function f() { try { throw 1; } catch (e) { throw 2; } finally { return 3; } } f()", "let r; try { try { throw 1; } finally { throw 2; } } catch (e) { r = e; } r",
  "let r = []; for (let i = 0; i < 3; i++) { try { if (i === 1) continue; r.push(i); } finally { r.push('f' + i); } } r.join()",
  "let r = []; for (let i = 0; i < 3; i++) { try { if (i === 1) break; r.push(i); } finally { r.push('f' + i); } } r.join()",
  "let r = []; outer: for (let i = 0; i < 2; i++) { for (let j = 0; j < 2; j++) { try { if (j === 1) continue outer; r.push(i + '' + j); } finally { r.push('f'); } } } r.join()",
  "let r = 0; for (let i = 0; i < 3; i++) { try { throw i; } catch (e) { r += e; } finally { r += 10; } } r",
  "let r = []; while (true) { try { break; } finally { r.push('fin'); } } r.join()", "function f() { for (;;) { try { return 'ret'; } finally { break; } } return 'after'; } f()",
  "function f() { let i = 0; while (i < 3) { try { i++; continue; } finally { if (i === 2) return 'early ' + i; } } return 'end'; } f()",
  "let r; try { try { throw 'a'; } catch (e) { throw e + 'b'; } } catch (e) { r = e; } r", "let r; try { try { throw 'a'; } finally { } } catch (e) { r = e; } r",
  "let log = []; try { try { throw 'in'; } finally { try { throw 'inner'; } catch (e) { log.push(e); } } } catch (e) { log.push(e); } log.join()",
  "let log = []; function f() { try { try { return 'x'; } finally { log.push(1); } } finally { log.push(2); } } f() + log.join()",
  "switch (1) { case 1: try { throw 'sw'; } catch (e) { console.log(e); } }", "let r = 0; label: try { r = 1; break label; } finally { r += 10; } r",
  // Throwing through functions and built-ins.
  "function g() { throw new Error('deep'); } function f() { return g(); } let r; try { f(); } catch (e) { r = e.message; } r",
  "function f(n) { if (n === 0) throw 'bottom'; return f(n - 1); } let r; try { f(50); } catch (e) { r = e; } r",
  "let s = ''; try { [1, 2, 3].forEach((x) => { if (x === 2) throw 'stop'; s += x; }); } catch (e) { s += e; } s",
  "let r; try { [3, 1, 2].sort((a, b) => { throw 'cmp'; }); } catch (e) { r = e; } r", "let a = [3, 1, 2]; try { a.sort((x, y) => { throw 1; }); } catch (e) {} a.join()",
  "let r; try { [1, 2].map((x) => x.y.z); } catch (e) { r = String(e); } r", "let r; try { JSON.parse('[1]', () => { throw 'rev'; }); } catch (e) { r = e; } r",
  "let r; try { JSON.stringify({a: 1}, () => { throw 'rep'; }); } catch (e) { r = e; } r", "let r; try { JSON.stringify({toJSON() { throw 'tj'; }}); } catch (e) { r = e; } r",
  "let o = {get g() { throw 'getter'; }}; let r; try { o.g; } catch (e) { r = e; } r", "let o = {set s(v) { throw 'setter ' + v; }}; let r; try { o.s = 1; } catch (e) { r = e; } r",
  "let r; try { [1, 2].reduce((a, b) => { throw a + b; }); } catch (e) { r = e; } r", "let r; try { 'abc'.replace('b', () => { throw 'rf'; }); } catch (e) { r = e; } r",
  "let r = []; [1, 2, 3].forEach((x) => { try { if (x === 2) throw x; r.push(x); } catch (e) { r.push('c' + e); } }); r.join()",
  "let r; try { [1].find(() => { throw new RangeError('in find'); }); } catch (e) { r = e instanceof RangeError; } r",
  "let f = () => { throw 'arrow'; }; let r; try { f(); } catch (e) { r = e; } r", "let r; try { (function () { throw 'iife'; })(); } catch (e) { r = e; } r",
  "let f = function () { 'use strict'; throw this; }; let r; try { f.call('ctx'); } catch (e) { r = e; } r",
  // Catch bindings and scopes.
  "let e = 'outer'; try { throw 'inner'; } catch (e) { } e", "let fs = []; for (let i = 0; i < 3; i++) { try { throw i; } catch (e) { fs.push(() => e); } } fs.map((f) => f()).join()",
  "let r; try { throw 1; } catch (e) { e = 5; r = e; } r", "let r; try { throw 1; } catch (e) { let inner = e + 1; r = inner; } r", "try { throw 1; } catch (e) { var hoisted = e; } hoisted",
  "let r; try { throw 1; } catch (e) { { let e = 2; r = e; } } r", "try {} catch (e) { let e = 1; }", "try { throw 1; } catch (e) { const g = () => e * 2; console.log(g()); }",
  "let r = 'unset'; try { } catch (e) { r = 'no'; } finally { r = 'fin'; } r", "let x = 0; try { x = 1; } finally { x = x * 10; } x",
  // Syntax.
  "try {}", "try { } catch", "throw\n1", "try { } catch (1) { }", "try { } finally", "try 1; catch (e) {}", "catch (e) {}", "let r; try { throw 1 } catch (e) { r = e } r",
  // new.
  "function P(x) { this.x = x; } let p = new P(3); p.x", "function P(x) { this.x = x; } P.prototype.double = function () { return this.x * 2; }; new P(21).double()",
  "function P() {} let p = new P(); [p instanceof P, p.constructor === P, Object.getPrototypeOf(p) === P.prototype].join()", "function P() { this.a = 1; } new P",
  "function P() { this.a = 1; } Object.keys(new P()).join()", "function C() { return {k: 1}; } new C().k", "function C() { this.k = 0; return 5; } new C().k",
  "function C() { return null; } typeof new C()", "function C() { return () => 'fn'; } new C()()", "let F = function () { this.v = 'expr'; }; new F().v",
  "let f = () => 1; new f()", "let o = {m() {}}; new o.m()", "new Math.max()", "let x = 5; new x()", "new undefined()", "let o = {}; new o.missing()", "new (function () { this.z = 9; })().z",
  "let ns = {K: function (v) { this.v = v; }}; new ns.K(4).v", "let ns = {K: function (v) { this.v = v; }}; new ns['K'](5).v", "function A(v) { this.v = v; } let B = A.bind(null, 7); let b = new B(); [b.v, b instanceof A, b instanceof B].join()",
  "function A(a, b) { this.s = a + b; } let B = A.bind({ignored: 1}, 1); new B(2).s", "let o = new Object(); typeof o + Object.keys(o).length", "new Object({k: 2}).k", "new Object(null) !== null",
  "new Array(3).length", "new Array(1, 2).join()", "new Error('e').message", "new Object(undefined) instanceof Object",
  "function C() { this.self = this; } let c = new C(); c.self === c", "function Counter() { this.n = 0; } Counter.prototype.inc = function () { this.n++; return this; }; new Counter().inc().inc().n",
  "function P() {} P.prototype = null; Object.getPrototypeOf(new P()) === Object.prototype", "function P() {} P.prototype = 5; typeof new P()", "function P() {} P.prototype.k = 'shared'; let a = new P(); let b = new P(); a.k + b.k",
  "function P() {} let p = new P(); P.prototype.late = 1; p.late", "function P() {} P.prototype = {m() { return 'replaced'; }}; new P().m()", "function P() {} new P().constructor.name",
  "function Outer() { this.inner = new Inner(); } function Inner() { this.v = 'in'; } new Outer().inner.v", "function C(n) { if (n > 0) this.child = new C(n - 1); this.n = n; } new C(3).child.child.n",
  "function C() { throw new Error('ctor'); } let r; try { new C(); } catch (e) { r = e.message; } r", "function C() { this.a = 1; } let c = new C; c.a",
  "function make() { return function () { this.made = true; }; } new (make())().made", "function C() {} typeof new C() === 'object'",
  // instanceof.
  "[] instanceof Array", "[] instanceof Object", "({}) instanceof Array", "5 instanceof Number", "'s' instanceof String", "null instanceof Object", "(() => 1) instanceof Function",
  "(() => 1) instanceof Object", "function F() {} new F() instanceof F", "function F() {} function G() {} new F() instanceof G", "Object.create(null) instanceof Object", "({}) instanceof 5",
  "({}) instanceof {}", "1 instanceof {}", "function F() {} F.prototype = 3; ({}) instanceof F", "function F() {} F.prototype = 3; 1 instanceof F", "Math instanceof Object",
  "function F() {} let o = Object.create(F.prototype); o instanceof F", "function F() {} let p = new F(); F.prototype = {}; p instanceof F", "let B = function () {}.bind(null); ({}) instanceof B",
  "let o = {}; o instanceof Object && !(o instanceof Function)", "Object instanceof Function", "Function instanceof Object", "JSON instanceof Object", "new TypeError() instanceof Error",
  "let r; try { ({}) instanceof undefined; } catch (e) { r = String(e); } r", "let x = {} instanceof Object; x",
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
