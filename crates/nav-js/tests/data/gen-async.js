// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-async.js > tests/data/async.tsv
// Generates tests/data/async.tsv: async functions and `await`, run by
// Node.js in a fresh realm each, its microtasks drained after the script,
// with the harness and the run-end rules of tests/data/gen-promises.js,
// except that its console is made in the realm.
const util = require("util");
const vm = require("vm");

const cases = [
  // Async functions as values.
  "async function f() { return 1; } f().then((v) => console.log(v))", "async function f() {} f() instanceof Promise", "async function f() {} typeof f", "async function f(a, b) {} f.length",
  "async function f() {} f.name", "let g = async () => 1; g.name", "async function f() {} String(f)", "let g = async (x) => x; String(g)", "let g = async x => x * 2; g(4).then(console.log)",
  "async function f() {} console.log(f)", "console.log(async () => 1)", "async function f() {} 'prototype' in f", "async function f() {} let r; try { new f(); } catch (e) { r = String(e); } r",
  "let o = { async m() { return this.v; }, v: 7 }; o.m().then(console.log)", "class A { async m() { return 'am'; } static async s() { return 'as'; } } new A().m().then(console.log); A.s().then(console.log)",
  "let f = async function named() { return named.name; }; f().then(console.log)", "async function f() { return f; } f().then((v) => console.log(v === f))",
  // Order.
  "async function f() { console.log('in f'); } f(); console.log('after f')", "async function f() { console.log('before'); await null; console.log('after'); } f(); console.log('sync')",
  "async function a() { console.log('a1'); await null; console.log('a2'); await null; console.log('a3'); } async function b() { console.log('b1'); await null; console.log('b2'); } a(); b(); console.log('main')",
  "async function f() { await null; console.log('f'); } Promise.resolve().then(() => console.log('p')); f(); Promise.resolve().then(() => console.log('q'))",
  "async function f() { return 'v'; } f().then((v) => console.log('then', v)); Promise.resolve().then(() => console.log('p1')).then(() => console.log('p2'))",
  "async function f() { return Promise.resolve('adopted'); } f().then(console.log); Promise.resolve().then(() => console.log('t1')).then(() => console.log('t2')).then(() => console.log('t3'))",
  "async function f() { return await Promise.resolve('awaited'); } f().then(console.log); Promise.resolve().then(() => console.log('t1')).then(() => console.log('t2')).then(() => console.log('t3'))",
  "async function f() { const v = await {then(r) { r('thenable'); }}; console.log(v); } f(); Promise.resolve().then(() => console.log('t1')).then(() => console.log('t2')).then(() => console.log('t3'))",
  "async function f() { await undefined; console.log('awaited undefined'); } f()", "async function f() { console.log(await 5, await 'x', await null); } f()",
  "async function f() { const p = new Promise((r) => setTimeoutLike = r); } let setTimeoutLike; f(); 'pending'",
  "let resolveLater; const later = new Promise((r) => { resolveLater = r; }); async function f() { console.log('got', await later); } f(); console.log('waiting'); resolveLater('now')",
  "async function f(n) { console.log('start', n); await null; console.log('end', n); } f(1); f(2); f(3)",
  "async function inner() { await null; console.log('inner'); return 'i'; } async function outer() { console.log('outer', await inner()); } outer(); console.log('sync')",
  "async function f() { for (let i = 0; i < 3; i++) { await null; console.log('loop', i); } } f(); Promise.resolve().then(() => console.log('x')).then(() => console.log('y'))",
  // Rejections and exceptions.
  "async function f() { throw new Error('boom'); } f().catch((e) => console.log('caught', e.message))", "async function f() { throw new Error('unhandled'); } f(); 'done'",
  "async function f() { console.log('runs'); throw 1; } let p = f(); console.log('sync after throw'); p.catch((e) => console.log('later', e))",
  "async function f() { try { await Promise.reject(new Error('r')); } catch (e) { console.log('caught', e.message); } return 'ok'; } f().then(console.log)",
  "async function f() { await Promise.reject('plain'); } f().catch((e) => console.log('rejected with', e))", "async function f() { await Promise.reject('plain'); console.log('never'); } f(); 1",
  "async function f() { try { await null; null.x; } catch (e) { console.log(e.name); } } f()", "async function f() { try { await null; throw 'inner'; } catch (e) { console.log('c', e); await null; console.log('after await in catch'); } } f()",
  "async function f() { try { return await Promise.reject('x'); } catch (e) { return 'recovered ' + e; } } f().then(console.log)",
  "async function f() { try { await null; return 'from try'; } finally { console.log('finally runs'); } } f().then(console.log)",
  "async function f() { try { await Promise.reject('e'); } finally { console.log('finally'); } } f().catch((e) => console.log('caught', e))",
  "async function f() { await null; return undefinedVariable; } f().catch((e) => console.log(String(e)))", "async function f() { const e = await Promise.reject(1).catch((x) => x + 1); console.log(e); } f()",
  "async function f() { throw new TypeError('t'); } f().then(() => {}, (e) => console.log(e instanceof TypeError))",
  // Expressions with await.
  "async function f() { console.log(1 + await 2 * 3); } f()", "async function f() { let x = 10; console.log(x + await (x = 1, 5)); } f()", "async function f() { console.log([await 1, await 2, 3]); } f()",
  "async function f() { console.log({a: await 1, b: 2}); } f()", "async function f() { console.log(`t${await 'x'}${await 'y'}`); } f()", "async function f() { console.log(Math.max(await 3, await 7)); } f()",
  "async function f() { let o = {v: 'self', m(x) { return this.v + x; }}; console.log(o.m(await '!')); } f()", "async function f() { let a = 0; console.log(a || await 'or', a && await 'and', a ?? await 'nullish'); } f()",
  "async function f() { let log = []; let t = () => (log.push('t'), true); console.log(t() ? await 'yes' : 'no', log.join()); } f()", "async function f() { let x = 1; x += await 2; console.log(x); } f()",
  "async function f() { let o = {p: 1}; o.p += await 4; console.log(o.p); } f()", "async function f() { let o = {}; o[await 'k'] = await 'v'; console.log(o.k); } f()",
  "async function f() { let log = []; let a = () => (log.push('a'), 1); let b = async () => (log.push('b'), 2); let c = () => (log.push('c'), 3); console.log(a() + await b() + c(), log.join()); } f()",
  "async function f() { let x = 'before'; let p = Promise.resolve().then(() => { x = 'changed'; }); console.log(x + await 'y'); } f()",
  "async function f() { let arr = [1, 2]; console.log(arr[await 1]); } f()", "async function f() { console.log(typeof await 1, !(await false), -(await 4)); } f()",
  "async function f() { let calls = []; let obj = {get g() { calls.push('get'); return (v) => v; }}; console.log(obj.g(await 'arg'), calls.join()); } f()",
  "async function f() { const [a, b] = await Promise.all([1, 2]); console.log(a + b); } f()", "async function f() { const {x} = await {x: 'destructured'}; console.log(x); } f()",
  "async function f() { console.log(await new Promise((r) => r('constructed'))); } f()", "async function f() { console.log(await await await 'triple'); } f()",
  "async function f() { return [await 1, await 2].join(); } f().then(console.log)", "async function f() { console.log(new Array(await 3).length); } f()",
  // Statements with await.
  "async function f() { if (await true) console.log('then'); else console.log('else'); } f()", "async function f() { let i = 0; while (await (i < 3)) { i++; } console.log('i', i); } f()",
  "async function f() { let s = 0; for (const x of [1, 2, 3]) s += await x; console.log(s); } f()", "async function f() { for (const k in {a: 1, b: 2}) console.log(await k); } f()",
  "async function f() { for (const x of await Promise.resolve([4, 5])) console.log(x); } f()", "async function f() { let i = 0; do { await null; i++; } while (i < 3); console.log('do', i); } f()",
  "async function f() { outer: for (let i = 0; i < 3; i++) { for (let j = 0; j < 3; j++) { await null; if (j === 1) continue outer; if (i === 2) break outer; console.log(i, j); } } } f()",
  "async function f() { let fs = []; for (let i = 0; i < 3; i++) { await null; fs.push(() => i); } console.log(fs.map((g) => g()).join()); } f()",
  "async function f() { switch (await 2) { case 1: console.log('one'); case 2: console.log('two'); await null; console.log('still two'); case 3: console.log('three'); break; default: console.log('default'); } } f()",
  "async function f() { lbl: { await null; console.log('in block'); break lbl; } console.log('after block'); } f()", "async function f() { let x = await 1; { let x = await 2; console.log('inner', x); } console.log('outer', x); } f()",
  "async function f(n) { if (n === 0) return 0; return n + await f(n - 1); } f(10).then(console.log)", "async function f() { let total = 0; for (let i = 0; i < 1000; i++) total += await i; return total; } f().then(console.log)",
  "async function f() { var v = await 'var'; return v; } f().then(console.log)", "async function f() { let a = await 1; const b = await 2; return a + b; } f().then(console.log)",
  "async function f() { for (let i = 0; i < 2; i++) { try { await Promise.reject(i); } catch (e) { console.log('caught', e); continue; } console.log('unreached'); } } f()",
  // Parameters, this and closures.
  "async function f({a, b} = {a: 1, b: 2}, ...rest) { return a + b + rest.length; } f(undefined, 9, 9).then(console.log)", "async function f(x = await1()) { return x; } function await1() { return 'dflt'; } f().then(console.log)",
  "let o = {v: 'this', async m() { await null; return this.v; }}; o.m().then(console.log)", "let o = {v: 'arrow this', m() { return (async () => { await null; return this.v; })(); }}; o.m().then(console.log)",
  "async function f() { let count = 0; const inc = () => ++count; await null; inc(); await null; inc(); return count; } f().then(console.log)",
  "async function f() { let x = 1; let g = () => x; await null; x = 2; return g(); } f().then(console.log)", "class A { constructor() { this.v = 'field'; } async m() { await null; return this.v; } } new A().m().then(console.log)",
  "class B { async m() { return 'base'; } } class C extends B { async m() { return 'derived+' + await super.m(); } } new C().m().then(console.log)",
  // With promises.
  "async function f(v) { await null; return v; } Promise.all([f(1), f(2), f(3)]).then((r) => console.log(r))", "async function slow() { await null; await null; return 'slow'; } async function fast() { return 'fast'; } Promise.race([slow(), fast()]).then(console.log)",
  "async function f() { return 1; } f().then((v) => { console.log(v); return f(); }).then(console.log)", "async function f() {} f().then((v) => console.log(v))",
  "async function f() { await Promise.all([]); console.log('all empty'); } f()", "async function f() { const p = f2(); console.log('got promise'); return p; } async function f2() { return 'f2'; } f().then(console.log)",
  "let order = []; async function f() { order.push(1); await null; order.push(3); } f(); order.push(2); Promise.resolve().then(() => console.log(order.join()))",
  // for...of over maps and sets.
  "async function f(s) { let out = []; for (const x of s) { out.push(await x); s.delete(x + 1); } return out; } f(new Set([1, 2, 3, 4])).then((v) => console.log(v))",
  "async function f(m) { for (const [k, v] of m) { await null; console.log(k, v); } } let m = new Map([[1, 'a'], [2, 'b']]); f(m); m.set(3, 'c')",
  "async function f(s) { for (const x of s) { await null; if (x === 2) return 'out'; } } let s = new Set([1, 2, 3]); f(s).then((v) => console.log(v, [...s]))",
  // Errors the promise machinery makes in a resumed function have its frame.
  "async function f() { await null; try { Promise.resolve.call(1); } catch (e) { console.log(e.stack); } } f()",
  "async function f() { try { Promise.resolve.call(1); } catch (e) { console.log(e.stack); } } f()",
  // Refusals and syntax.
  "async function f() { await }", "async function f() { await; }", "function f() { await 1; }", "async function f() { return 1 }; f()",
];
const frames = /(\n( *)at (?:[^\n()]* \([^\n()]*\)|[^\n ]*:\d+:\d+|<anonymous>))+/g;
const normalize = text => text.replace(frames, (_, frame, indent) => "\n" + indent + "at <anonymous>");
// The stacks of a realm, as V8 writes them, without the host's frames.
const host = file => typeof file === "string" && (file.startsWith("node:") || file === __filename);
const STACKS = `(host) => {
  Error.prepareStackTrace = (error, sites) => Error.prototype.toString.call(error)
    + sites.filter((site) => !host(site.getFileName())).map((site) => "\\n    at " + site).join("");
}`;
const render = v => Array.isArray(v) ? "[" + v.map(renderValue).join(", ") + "]"
  : "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
const renderFunction = f => f.name ? `[Function: ${f.name}]` : "[Function (anonymous)]";
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : typeof x === "function" ? renderFunction(x) : (x !== null && typeof x === "object" ? render(x) : String(x));
const show = v => typeof v === "string" ? JSON.stringify(v) : typeof v === "function" ? renderFunction(v) : (v !== null && typeof v === "object" ? render(v) : String(v));

// `queueMicrotask` for a realm: one job on the realm's own queue, queued at
// once like Node.js's, whose exception escapes to `report`.
const QUEUE = `(report) => {
  const resolved = Promise.resolve();
  const then = Promise.prototype.then;
  return {
    queueMicrotask(callback) {
      if (typeof callback !== "function") throw new TypeError("not in the table");
      then.call(resolved, () => { try { callback(); } catch (e) { report(e); } });
    },
  }.queueMicrotask;
}`;

let current = null;
process.on("unhandledRejection", (reason) => {
  if (!current) throw new Error("a rejection outside any case");
  current.unhandled.push(reason);
});

// Runs `source` as `node` would, and returns its row.
async function run(source) {
  const state = { logged: [], stopped: false, failure: undefined, unhandled: [] };
  current = state;
  const log = (...args) => { if (!state.stopped) state.logged.push("log\t" + normalize(util.format(...args))); };
  const sandbox = {};
  const context = vm.createContext(sandbox, { microtaskMode: "afterEvaluate" });
  // A console made in the realm: a host function as a reaction would run
  // on the host's queue, after the realm's.
  sandbox.console = vm.runInContext("(log) => { const l = (...a) => log(...a); return { log: l, info: l, warn: l, error: l, debug: l }; }", context)(log);
  vm.runInContext(STACKS, context)(host);
  sandbox.queueMicrotask = vm.runInContext(QUEUE, context)((e) => {
    if (!state.stopped) { state.stopped = true; state.failure = { value: e }; }
  });
  const RealmError = vm.runInContext("Error", context);
  const describe = e => e instanceof RealmError ? Error.prototype.toString.call(e) : String(e);
  let result;
  let script;
  try { script = new vm.Script(source); }
  catch (e) { result = "error\tSyntax\t" + e.message; }
  if (script) {
    let value;
    let thrown;
    try { value = script.runInContext(context); }
    catch (e) { thrown = { value: e }; }
    // Node.js reports unhandled rejections once the realm's queue drained.
    await new Promise((resolve) => setImmediate(resolve));
    if (thrown) result = "error\tUncaught\t" + describe(thrown.value);
    else if (state.failure) result = "error\tUncaught\t" + describe(state.failure.value);
    else if (state.unhandled.length > 0) result = "error\tUncaught\t" + describe(state.unhandled[0]);
    else result = "ok\t" + show(value);
  }
  current = null;
  return JSON.stringify(source) + "\t" + JSON.stringify([...state.logged, result].join("\n"));
}

(async () => {
  const lines = [];
  for (const source of cases) lines.push(await run(source));
  process.stdout.write(lines.join("\n") + "\n");
})();
