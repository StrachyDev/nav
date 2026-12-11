// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-classes.js > tests/data/classes.tsv
// Generates tests/data/classes.tsv: classes, `extends`, `super`, fields,
// static members, accessors, rest parameters and `new.target`'s effects,
// run by Node.js in a fresh realm each. Columns and display as in
// tests/data/gen-exceptions.js.
const util = require("util");
const vm = require("vm");

const cases = [
  // Declarations, expressions, calls.
  "class A {} typeof A", "class A {} A.name", "let B = class {}; B.name", "let C = class Named {}; C.name", "(class {}).name", "class A {} A.length",
  "class A { constructor(a, b) {} } A.length", "class A {} let a = new A(); a instanceof A", "class A {} A()", "class A {} A.call({})", "let C = class {}; C()",
  "class A {} String(A)", "class A { m() { return 1; } } String(A)", "class A {} Object.getPrototypeOf(A) === Function.prototype", "class A {} Object.getPrototypeOf(A.prototype) === Object.prototype",
  "class A {} A.prototype.constructor === A", "class A {} Object.keys(A.prototype).length", "class A { m() {} } Object.keys(A.prototype).length", "class A { m() {} } Object.getOwnPropertyNames(A.prototype).join()",
  "class A {} A.prototype = {}; A.prototype.constructor === A", "class A {} let r; try { 'use strict'; A.prototype = 5; } catch (e) { r = String(e); } r", "class A {} delete A.prototype",
  "class A {} new A", "A; class A {}", "let r; try { new A(); } catch (e) { r = String(e); } class A {} r", "class A {} class A {}", "class A {} A = 5; A",
  "let x = class A { m() { return A; } }; typeof A", "let x = class A { m() { return A; } }; new x().m() === x", "class A { m() { A = 1; } } let r; try { new A().m(); } catch (e) { r = String(e); } r",
  "{ class Inner {} } typeof Inner", "class A extends A {}", "let r; try { class A extends A {} } catch (e) { r = String(e); } r",
  // Constructors and instances.
  "class P { constructor(x, y) { this.x = x; this.y = y; } } let p = new P(1, 2); p.x + p.y", "class P { constructor(x) { this.x = x; } sum() { return this.x + 1; } } new P(4).sum()",
  "class P { constructor() { return {k: 1}; } } new P().k", "class P { constructor() { this.a = 1; return 5; } } new P().a", "class P { constructor() { return null; } } new P() === null",
  "class P {} let p = new P(); Object.getPrototypeOf(p) === P.prototype", "class P { constructor() { this.a = 1; } } Object.keys(new P()).join()", "class A { constructor() {} constructor() {} }",
  "class A { get constructor() {} }", "class A { static constructor() { return 'static'; } } A.constructor()", "class P { m() { return this; } } let m = new P().m; m()",
  "class C { constructor() { this.self = this; } } let c = new C(); c.self === c", "class C { constructor(n) { if (n > 0) this.child = new C(n - 1); this.n = n; } } new C(3).child.child.n",
  "class C { constructor() { throw new Error('ctor'); } } let r; try { new C(); } catch (e) { r = e.message; } r",
  // Methods, statics, accessors.
  "class A { m() { return 'm'; } static s() { return 's'; } } new A().m() + A.s()", "class A { static s() { return this === A; } } A.s()", "class A { static s() {} } typeof new A().s",
  "class A { m() {} } typeof A.m", "class A { m() {} } A.prototype.m.name", "class A { static s() {} } A.s.name", "class A { get g() { return 1; } } A.prototype.hasOwnProperty('g')",
  "class A { get g() { return this.v * 2; } set g(x) { this.v = x; } } let a = new A(); a.g = 5; a.g + a.v", "class A { get g() { return 1; } } let a = new A(); a.g = 2; a.g",
  "class A { static get g() { return 'sg'; } } A.g", "class A { get x() { return 'getter'; } } Object.keys(new A()).length", "class A { 'quoted key'() { return 'q'; } } new A()['quoted key']()",
  "class A { 1() { return 'one'; } } new A()[1]()", "class A { get() { return 'named get'; } set() { return 'named set'; } static() { return 'named static'; } } let a = new A(); a.get() + a.set() + a.static()",
  "class A { static static() { return 'ss'; } } A.static()", "class A { m() { return 1; } m() { return 2; } } new A().m()", "class A { get m() { return 1; } m() { return 2; } } new A().m()",
  "class A { m() {} } let a = new A(); a.m === new A().m", "class A { static name() { return 'n'; } } A.name()", "class A { static prototype() {} }", "class A { m(a, b) {} } A.prototype.m.length", "class A { m() {} } new A().m.call(5)", "class A { m() { return typeof this; } } A.prototype.m.call(undefined)",
  "class A { m() { 'use strict'; return this; } } let f = new A().m; f() === undefined",
  // Fields.
  "class A { x = 1; } new A().x", "class A { x = 1; y = this.x + 1; } new A().y", "class A { x; } 'x' in new A()", "class A { x; } new A().x", "class A { x = 1 } Object.keys(new A()).join()",
  "class A { x = 1; constructor() { this.y = this.x + 1; } } new A().y", "class A { static s = 5; } A.s", "class A { static s = this.name; } A.s", "class A { static a = 1; static b = A.a + 1; } A.b",
  "class A { x = () => this; } let a = new A(); a.x() === a", "class A { f = function () { return 'f'; } } new A().f.name", "class A { g = () => 1 } new A().g.name", "class A { constructor = 1 }",
  "class A { static prototype = 1 }", "class A { x = 1; x = 2; } new A().x", "let n = 0; class A { id = ++n; } new A().id + new A().id", "class A { a = 1\n b = 2 } new A().b",
  "class A { 'q' = 1; 2 = 'two'; } let a = new A(); a.q + a[2]", "class A { x = this; } let a = new A(); a.x === a", "class A { static x = new A(); } A.x instanceof A",
  "class A { x = 1; } class B extends A { y = this.x + 1; } new B().y", "class A { constructor() { this.order = ['ctor']; } } class B extends A { f = this.order.push('field'); } new B().order.join()",
  "class A { x = 'base'; } class B extends A { x = 'derived'; } new B().x", "class A { static a = 'sa'; } class B extends A {} B.a", "class A { x = 1; } JSON.stringify(new A())", "class A { m() {} x = 1; } Object.getOwnPropertyNames(new A()).join()",
  // extends and super.
  "class A { constructor(x) { this.x = x; } } class B extends A { constructor() { super(5); } } new B().x", "class A {} class B extends A {} new B() instanceof A",
  "class A { constructor(a, b) { this.s = a + b; } } class B extends A {} new B(1, 2).s", "class A { constructor(...args) { this.n = args.length; } } class B extends A {} new B(1, 2, 3).n",
  "class A {} class B extends A { constructor() { this.x = 1; } } let r; try { new B(); } catch (e) { r = String(e); } r", "class A {} class B extends A { constructor() {} } let r; try { new B(); } catch (e) { r = String(e); } r",
  "class A {} class B extends A { constructor() { super(); super(); } } let r; try { new B(); } catch (e) { r = String(e); } r", "class A {} class B extends A { constructor() { return {o: 1}; } } new B().o",
  "class A {} class B extends A { constructor() { super(); return 5; } } let r; try { new B(); } catch (e) { r = String(e); } r", "class A {} class B extends A { constructor() { return undefined; } } let r; try { new B(); } catch (e) { r = String(e); } r",
  "class A { m() { return 'A'; } } class B extends A { m() { return 'B' + super.m(); } } new B().m()", "class A { static s() { return 'sA'; } } class B extends A { static s() { return 'sB' + super.s(); } } B.s()",
  "class A { get g() { return 'gA:' + this.v; } } class B extends A { constructor() { super(); this.v = 'b'; } get g() { return super.g + '!'; } } new B().g",
  "class A { m() { return this.tag; } } class B extends A { constructor() { super(); this.tag = 'bt'; } m() { return super.m(); } } new B().m()", "class A {} class B extends A { m() { return super.missing; } } new B().m()",
  "class A {} class B extends A { m() { return super.nope(); } } let r; try { new B().m(); } catch (e) { r = String(e); } r", "class A { m() { return 1; } } class B extends A { m() { return super['m'](); } } new B().m()",
  "class A { m() { return 'a'; } } class B extends A { m() { const f = () => super.m(); return f(); } } new B().m()", "class A { toString() { return 'A!'; } } class B extends A { m() { return super.toString(); } } new B().m()",
  "class B { m() { return super.toString(); } } new B().m()", "class B { m() { return super.hasOwnProperty('m'); } } new B().m()", "class A {} class B extends A { constructor() { super(); this.ok = true; } } new B().ok",
  "class A {} class B extends A {} Object.getPrototypeOf(B) === A", "class A {} class B extends A {} Object.getPrototypeOf(B.prototype) === A.prototype",
  "class A { static s() { return 1; } } class B extends A {} B.s()", "class A {} class B extends A {} class C extends B {} let c = new C(); [c instanceof A, c instanceof B, c instanceof C].join()",
  "class A { constructor() { this.who = 'A'; } } class B extends A { constructor() { super(); this.who += 'B'; } } class C extends B { constructor() { super(); this.who += 'C'; } } new C().who",
  "class A { m() { return 'A'; } } class B extends A { m() { return super.m() + 'B'; } } class C extends B { m() { return super.m() + 'C'; } } new C().m()",
  "function F(x) { this.x = x; } F.prototype.get = function () { return this.x; }; class B extends F { constructor() { super(7); } } new B().get()", "class B extends null {} typeof B",
  "class B extends null {} let r; try { new B(); } catch (e) { r = String(e); } r", "class B extends null {} Object.getPrototypeOf(B.prototype)", "let r; try { class B extends 5 {} } catch (e) { r = String(e); } r",
  "let r; try { class B extends {} {} } catch (e) { r = String(e); } r", "let r; try { class B extends (() => 1) {} } catch (e) { r = String(e); } r", "function F() {} F.prototype = 5; let r; try { class B extends F {} } catch (e) { r = String(e); } r",
  "let r; try { class B extends undefined {} } catch (e) { r = String(e); } r", "class A {} let r; try { class B extends A { constructor() { super(); } m() { super(); } } } catch (e) { r = e.name; } r", "class A { m() { super(); } }",
  "function f() { super.x; }", "class A { constructor() { this.a = 1; } } class B extends A { constructor() { let t; try { t = this; } catch (e) { t = e.name; } super(); this.t = t; } } new B().t",
  "class A { constructor(x) { this.x = x; } } let B = A.bind(null, 3); class C extends B {} new C().x", "class A { m() { return 'm'; } } let B = class extends A {}; new B().m()",
  "class A { static create() { return new this(); } } class B extends A {} B.create() instanceof B", "class A { whoami() { return this.constructor.name; } } class B extends A {} new B().whoami()",
  "class A { constructor() { this.name = this.constructor.name; } } class B extends A {} new B().name",
  // Built-ins as parents.
  "class E extends Error {} let e = new E('m'); [e instanceof E, e instanceof Error, e.message, e.name, String(e)].join()", "class E extends Error { constructor(m) { super(m); this.name = 'E'; } } String(new E('msg'))",
  "class E extends Error { constructor(m) { super(m); this.name = 'E'; } } new E('s').stack.split('\n')[0]", "class E extends Error {} let r; try { throw new E('t'); } catch (e) { r = e instanceof E; } r",
  "class E extends Error {} throw new E('uncaught')", "class E extends TypeError {} new E('x') instanceof TypeError", "class E extends Error {} Object.prototype.toString.call(new E())",
  "class E extends Error {} console.log(new E('logged'))", "class E extends Error { constructor(m) { super(m); this.name = 'Named'; } } console.log(new E('nm'))", "class E extends Error { code = 7; } let e = new E('c'); e.code",
  "class O extends Object {} let o = new O(); [o instanceof O, Object.getPrototypeOf(O) === Object].join()", "class O extends Object { constructor() { super(); this.v = 1; } } new O().v",
  "class M extends Math.max {}",
  // More edges.
  "class A { static s = () => super.toString === Function.prototype.toString; } A.s()", "class A { x = super.toString; } typeof new A().x",
  "let classes = []; for (let i = 0; i < 3; i++) classes.push(class { v() { return i; } }); classes.map((C) => new C().v()).join()",
  "function make(base) { return class extends base { m() { return 'mixed ' + super.m(); } }; } class A { m() { return 'A'; } } new (make(A))().m()",
  "class A { get x() { return 1; } } class B extends A { get x() { return super.x + 1; } } new B().x", "class A { set x(v) { this._x = v; } } class B extends A {} let b = new B(); b.x = 3; b._x",
  "class A { m() { return this; } } class B extends A {} let b = new B(); b.m() === b", "class A { constructor() { this.init(); } init() { this.v = 'A'; } } class B extends A { init() { this.v = 'B'; } } new B().v",
  "class A { constructor() { this.v = this.f; } } class B extends A { f = 1; } new B().v", "class A { static count = 0; constructor() { A.count++; } } new A(); new A(); A.count",
  "class A { static inc() { return ++this.n; } static n = 0; } A.inc(); A.inc()", "class A {} A.prototype.extra = 'e'; new A().extra", "class A {} let a = new A(); a.constructor === A",
  "class A { m() {} } Object.getOwnPropertyNames(A).join()", "class A { static m() {} } Object.getOwnPropertyNames(A).join()", "class A { static m() {} } Object.keys(A).length",
  "class A {} A.x = 1; Object.keys(A).join()", "class A {} typeof A.prototype", "class A { 'constructor'() { this.q = 1; } } new A().q", "class A extends Object {} new A() instanceof Object",
  "class A extends null { constructor() { return Object.create(A.prototype); } } new A() instanceof A", "class B extends Error { constructor() { super('fixed'); } } new B().message",
  "class B extends Error { constructor(m) { super(m, {cause: 'why'}); } } new B('x').cause", "class B extends RangeError {} new B('r').name", "class B extends Error {} new B().stack.split('\\n')[0]",
  "class A { m() { return 'a'; } } class B extends A { m = () => super.m(); } new B().m()", "class A { static who() { return this.name; } } class B extends A {} B.who()",
  "class A { constructor() { return function () {}; } } typeof new A()", "class A { x = 1; } let a = new A(); delete a.x; 'x' in a", "class A { m() { return 1; } } A.prototype.m = function () { return 2; }; new A().m()",
  "class A {} Object.getOwnPropertyNames(new A()).length", "class A { constructor(a, ...rest) { this.n = rest.length; } } new A(1, 2, 3).n", "class A { 'm n'() { return 'sp'; } } new A()['m n']()",
  "class A { 0.5() { return 'half'; } } new A()[0.5]()", "class A { static 42 = 'n'; } A[42]", "class A { get 'a b'() { return 1; } } new A()['a b']", "class A { m() { return super.m; } } typeof new A().m()",
  "class A {} class B extends A { m() { return super.constructor === A; } } new B().m()", "class A { static m() { return super.constructor === Function; } } A.m()",
  "class A { constructor() { this.x = 1; } } class B extends A { constructor() { super(); delete this.x; } } 'x' in new B()", "let C = class { static self = C; }; C.self === C",
  "class C { static self = C; } C.self === C", "class A { static m() { return this; } } let m = A.m; m()", "class A {} let B = A; A = null; new B() instanceof B",
  "class A { x = 1 } class B extends A { constructor() { super(); this.y = this.x; } } new B().y", 
  "class A { static name = 'renamed'; } Object.getOwnPropertyNames(A).join()", "class A { static length = 5; static x = 1; } Object.getOwnPropertyNames(A).join() + A.length",
  // Display.
  "class A {} console.log(A)", "let C = class {}; console.log(C)", "console.log(class {})", "class A {} class B extends A {} console.log(B)", "class P { constructor() { this.x = 1; } } console.log(new P())",
  "class P {} console.log(new P())", "class P { m() {} } console.log(new P(), [new P()])", "class A { static s = 1; } console.log(A)", "class A {} console.log({a: A})", "class A {} String(new A())",
  "class A {} Object.prototype.toString.call(new A())", "class A { get g() { return 1; } } console.log(new A())", "class A { x = 1; get g() { return 2; } } console.log(new A())",
  // Rest parameters.
  "function f(...r) { return r.length; } f(1, 2, 3)", "function f(a, ...r) { return a + ':' + r.join(); } f(1, 2, 3)", "function f(...r) { return Array.isArray(r); } f()", "function f(a, ...r) {} f.length",
  "let f = (...r) => r; f(1, 2).join('-')", "let f = (a, ...r) => r.length; f(1)", "function f(...r, b) {}", "function f(...r = 1) {}", "function f(...r) { return r; } f.call(null, 1, 2).join()",
  "function f(...r) { return r; } f.apply(null, [3, 4]).join()", "function f(x, ...r) { return r; } let g = f.bind(null, 1, 2); g(3).join()", "let o = { m(...a) { return a.length; } }; o.m(1, 2)",
  "function f(...r) { r.push(9); return r; } f(1).join()", "function outer(...r) { return () => r.length; } outer(1, 2, 3)()", "function f(...r) { return r; } String(f)",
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
