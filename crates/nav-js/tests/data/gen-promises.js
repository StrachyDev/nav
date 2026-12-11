// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-promises.js > tests/data/promises.tsv
// Generates tests/data/promises.tsv: promises, their jobs and
// `queueMicrotask`, run by Node.js in a fresh realm each. Columns and
// rendering as in tests/data/exceptions.tsv. Stacks leave out the frames
// of Node.js and of this file, which a `node` process running the script
// would not have: an error a job makes with no function of the script
// under way has no frames, as there. Each run of frames left, V8's
// `at <anonymous>` for its nameless built-ins included, becomes the one
// `at <anonymous>` line the engine writes.
//
// The realm drains its own microtask queue right after the script
// (`microtaskMode: 'afterEvaluate'`), so every line jobs log is captured.
// The run ends as it would under `node`, whose default is
// `--unhandled-rejections=throw`:
// - a script that throws ends the run: its queued jobs never run;
// - an exception that escapes a `queueMicrotask` callback ends it at once:
//   what later jobs log is dropped (V8 goes on draining the queue, the
//   `node` process would have exited);
// - after the queue drains, a rejection no handler took ends it with the
//   first such reason, which reaches the main process through its
//   `unhandledRejection` hook.
// A vm realm has no `queueMicrotask`: the one below queues a job on the
// realm's queue, exactly where Node.js's would queue it.
const util = require("util");
const vm = require("vm");

const cases = [
  // The order of jobs: one per reaction, in the order the reactions were
  // registered, after the script.
  "console.log(1); Promise.resolve().then(() => console.log(3)); console.log(2)",
  "Promise.resolve().then(() => console.log('a1')).then(() => console.log('a2')).then(() => console.log('a3')); Promise.resolve().then(() => console.log('b1')).then(() => console.log('b2')).then(() => console.log('b3'))",
  "const p = Promise.resolve(); p.then(() => console.log(1)); p.then(() => console.log(2)); p.then(() => console.log(3))",
  "let r; const p = new Promise((res) => { r = res; }); p.then(() => console.log('first')); p.then(() => console.log('second')); console.log('sync'); r(); console.log('after r')",
  "Promise.resolve().then(() => { console.log('outer'); Promise.resolve().then(() => console.log('inner')); }).then(() => console.log('outer next'))",
  "const log = []; Promise.resolve().then(() => log.push('a')); Promise.resolve().then(() => log.push('b')); log.push('sync'); log.join()",
  "Promise.resolve(1).then((v) => { console.log(v); return v + 1; }).then((v) => { console.log(v); return v * 10; }).then((v) => console.log(v))",
  "Promise.reject(1).then(() => console.log('no')).catch((e) => console.log('c', e)).then(() => console.log('after catch'))",
  "Promise.resolve().then(() => { throw 'oops'; }).then(() => console.log('skipped')).catch((e) => console.log('caught', e))",
  "Promise.resolve().then(() => { null.x; }).catch((e) => console.log(e instanceof TypeError, e.message))",
  "Promise.resolve().then(() => { missingName; }).catch((e) => console.log(String(e)))",
  "Promise.resolve(1).then(2).then((v) => console.log('passed', v))",
  "Promise.reject(3).then(4, 5).catch((e) => console.log('passed', e))",
  "Promise.resolve(1).then(undefined, () => console.log('no')).then((v) => console.log(v))",
  "Promise.reject(1).then(() => 'no', (e) => 'handled ' + e).then((v) => console.log(v))",
  "Promise.reject(new Error('m')).catch((e) => { console.log(e.message); throw new TypeError('again'); }).catch((e) => console.log(String(e)))",
  // A resolution with a promise or a thenable costs two more jobs.
  "new Promise((r) => r(Promise.resolve())).then(() => console.log('A')); Promise.resolve().then(() => console.log(1)).then(() => console.log(2)).then(() => console.log(3)).then(() => console.log(4))",
  "Promise.resolve().then(() => { console.log('a'); return Promise.resolve('x'); }).then((v) => console.log(v)); Promise.resolve().then(() => console.log(1)).then(() => console.log(2)).then(() => console.log(3)).then(() => console.log(4)).then(() => console.log(5))",
  "Promise.resolve().then(() => 'plain').then((v) => console.log(v)); Promise.resolve().then(() => console.log(1)).then(() => console.log(2)).then(() => console.log(3))",
  "const t = { then(r) { console.log('then called'); r(42); } }; Promise.resolve(t).then((v) => console.log(v)); Promise.resolve().then(() => console.log(1)).then(() => console.log(2)).then(() => console.log(3))",
  "const t = { then(r) { console.log('then called'); r(42); } }; new Promise((r) => r(t)).then((v) => console.log(v)); console.log('sync')",
  "const t = { get then() { console.log('get then'); return (r) => r(1); } }; Promise.resolve(t).then((v) => console.log('v', v)); console.log('sync')",
  "const t = { then() { throw new Error('t'); } }; Promise.resolve(t).catch((e) => console.log(e.message))",
  "Promise.resolve({ then(r) { r('ok'); throw new Error('ignored'); } }).then((v) => console.log(v), (e) => console.log('no', e))",
  "Promise.resolve({ then(r, j) { j('first'); r('second'); j('third'); } }).then((v) => console.log('f', v), (e) => console.log('r', e))",
  "Promise.resolve({ get then() { throw 'getter'; } }).catch((e) => console.log('caught', e))",
  "Promise.resolve({ then: 5 }).then((v) => console.log(typeof v, v.then))",
  "Promise.resolve({ then: null, a: 1 }).then((v) => console.log(v))",
  "const t = { then(r) { console.log(this === t); r(this === t); } }; Promise.resolve(t).then((v) => console.log(v))",
  "Promise.resolve({ then(a, b) { console.log(typeof a, typeof b, a.length, b.length, a.name === '', a === b); a(1); } }).then((v) => console.log(v))",
  "const inner = Promise.resolve('in'); Promise.resolve().then(() => inner).then((v) => console.log(v)); inner.then(() => console.log('inner then'))",
  "let calls = 0; const t = { then(r) { calls++; r(calls); } }; Promise.all([t, t]).then((v) => console.log(v, calls))",
  "const p = Promise.resolve(1); p.then = function (a, b) { console.log('own then'); return Promise.prototype.then.call(this, a, b); }; Promise.resolve().then(() => p).then((v) => console.log(v))",
  "let r; const p = new Promise((res) => { r = res; }); r({ then(f) { console.log('deferred thenable'); f('done'); } }); console.log('sync'); p.then((v) => console.log(v))",
  "const order = []; const t = { then(r) { order.push('then'); r(); } }; Promise.resolve(t).then(() => order.push('resolved')); Promise.resolve().then(() => order.push(1)).then(() => order.push(2)).then(() => order.push(3)).then(() => console.log(order.join()))",
  "const p = Promise.reject(new Error('inner')); Promise.resolve().then(() => p).catch((e) => console.log('outer caught', e.message))",
  "const o = {}; const p = Promise.resolve(o); o.then = (r) => { console.log('late then'); r('replaced'); }; new Promise((r) => r(p)).then((v) => console.log(v === o ? 'object' : v))",
  // `Promise.resolve`.
  "const p = Promise.resolve(1); Promise.resolve(p) === p",
  "const p = Promise.reject(1); p.catch(() => {}); Promise.resolve(p) === p",
  "const p = Promise.resolve(1); p.constructor = Object; Promise.resolve(p) === p",
  "const p = Promise.resolve(1); Object.defineProperty(p, 'constructor', { get() { console.log('read constructor'); return Promise; } }); Promise.resolve(p) === p",
  "Promise.resolve(5).then((v) => console.log(v))",
  "Promise.resolve().then((v) => console.log(v))",
  "Promise.resolve({ a: 1 }).then((v) => console.log(v.a))",
  "const r = Promise.resolve; r(1)",
  "Promise.resolve.call(1, 2)",
  "Promise.resolve.call({}, 2)",
  "Promise.resolve.call(undefined, 2)",
  "Promise.resolve.call(() => 1, 2)",
  "let p = Promise.resolve(1); p.constructor = {}; Promise.resolve.call(p.constructor, p) === p",
  // Resolving a promise with itself.
  "let r; const p = new Promise((res) => { r = res; }); r(p); p.catch((e) => console.log(e.message, e instanceof TypeError))",
  "const p = Promise.resolve().then(() => p); p.catch((e) => console.log(String(e)))",
  "const p = Promise.resolve().then(() => p); p.catch((e) => console.log(e))",
  "let r; const p = new Promise((res) => { r = res; }); r(p); p.catch((e) => console.log(e))",
  "const p = Promise.resolve().then(() => p); p.catch((e) => e.stack)",
  "const p = Promise.resolve().then(() => p); 1",
  // The executor.
  "new Promise((res, rej) => { console.log(typeof res, typeof rej, res.length, rej.length, res.name === '', rej.name === ''); })",
  "new Promise((res) => { console.log(String(res), res.hasOwnProperty('prototype')); })",
  "new Promise((res) => { console.log(res); })",
  "let r; new Promise((res) => { r = res; }); new r()",
  "let r; new Promise((res) => { r = res; }); ({}) instanceof r",
  "let r; new Promise((res) => { r = res; }); r.bind(null).name",
  "new Promise(() => { throw new Error('x'); }).catch((e) => console.log(e.message))",
  "new Promise(() => { null.y; }).catch((e) => console.log(String(e)))",
  "new Promise((r) => { r(1); throw new Error('x'); }).then((v) => console.log(v))",
  "new Promise((r, j) => { j(1); throw new Error('x'); }).catch((e) => console.log(e))",
  "new Promise((r) => { r(1); r(2); }).then((v) => console.log(v))",
  "new Promise((r, j) => { j('no'); r('yes'); }).catch((e) => console.log('rejected', e))",
  "new Promise((r, j) => { r(); j('late'); }).then(() => console.log('fulfilled'))",
  "let r; const p = new Promise((res) => { r = res; }); p.then((v) => console.log('got', v)); console.log('before'); r(5); console.log('after')",
  "'use strict'; new Promise(function () { console.log(this); })",
  "let n = 0; new Promise(() => { n++; }); n",
  "new Promise((r) => r()).then((v) => console.log(v))",
  "let r; new Promise((res) => { r = res; }).then((v) => console.log(v)); r.call({ ignored: true }, 'called')",
  "Promise()",
  "Promise(() => {})",
  "new Promise()",
  "new Promise(1)",
  "new Promise('abc')",
  "new Promise(null)",
  "new Promise({})",
  "new Promise([1, 2])",
  "new Promise(Object.create(null))",
  "new Promise(true)",
  "new Promise(-0)",
  "new Promise(new Error('e'))",
  "function F() {} new Promise(new F())",
  "new Promise(Math)",
  "new Promise(Promise.resolve(1))",
  "let r; try { new Promise(5); } catch (e) { r = e instanceof TypeError; } r",
  "typeof Promise",
  "Promise.name",
  "Promise.length",
  "Promise.prototype.constructor === Promise",
  "Object.getPrototypeOf(Promise.resolve()) === Promise.prototype",
  "Promise.resolve() instanceof Promise",
  "Promise.resolve() instanceof Object",
  "'then' in Promise.resolve()",
  "Promise.resolve().hasOwnProperty('then')",
  "[Promise.prototype.then.length, Promise.prototype.catch.length, Promise.prototype.finally.length].join()",
  "[Promise.resolve.length, Promise.reject.length, Promise.all.length, Promise.allSettled.length, Promise.any.length, Promise.race.length, Promise.withResolvers.length, Promise.try.length].join()",
  "[Promise.prototype.then.name, Promise.all.name, Promise.withResolvers.name, Promise.try.name].join()",
  "Object.keys(Promise.resolve(1)).length",
  "typeof Promise.prototype.then",
  // `then`.
  "const p = Promise.resolve(); p.then() !== p",
  "Promise.resolve(1).then() instanceof Promise",
  "Promise.prototype.then.call(1)",
  "Promise.prototype.then.call({})",
  "Promise.prototype.then.call(undefined)",
  "Promise.prototype.then.call('s')",
  "Promise.prototype.then.call([1])",
  "Promise.prototype.then.call(function f() {})",
  "Promise.prototype.then.call({ then() {} })",
  "const p = Promise.resolve(1); Object.defineProperty(p, 'constructor', { get() { console.log('ctor read'); return Promise; } }); p.then((v) => console.log(v)); console.log('after then')",
  "const p = Promise.resolve(1); p.constructor = 5; p.then()",
  "const p = Promise.resolve(1); p.constructor = 'x'; p.then()",
  "const p = Promise.resolve(1); p.constructor = null; p.then()",
  "const p = Promise.resolve(1); p.constructor = undefined; p.then((v) => console.log(v))",
  "const p = Promise.resolve(1); p.constructor = function Other() {}; p.then((v) => console.log(v))",
  "const p = Promise.resolve(1); p.constructor = {}; p.then((v) => console.log(v))",
  "const p = Promise.resolve(1); p.constructor = Object.create(Promise); p.then()",
  "const p = Promise.resolve(1); Object.defineProperty(p, 'constructor', { get() { throw 'ctor'; } }); let r; try { p.then(); } catch (e) { r = e; } r",
  "Promise.resolve(1).then(function () { 'use strict'; console.log(this); })",
  "Promise.resolve(1).then((v) => console.log(v), (e) => console.log('no'))",
  // `catch`.
  "Promise.reject(2).catch((e) => e * 2).then((v) => console.log(v))",
  "Promise.resolve(2).catch(() => console.log('no')).then((v) => console.log(v))",
  "Promise.prototype.catch.call({ then(a, b) { console.log(typeof a, typeof b); return 'r'; } }, () => {})",
  "Promise.prototype.catch.call(1)",
  "Promise.prototype.catch.call({})",
  "Promise.prototype.catch.call(undefined)",
  "Promise.prototype.catch.call(null)",
  "Promise.prototype.catch.call({ then: 5 })",
  "Promise.prototype.catch.call({ then: 'str' })",
  "Promise.prototype.catch.call({ then: {} })",
  "Promise.prototype.catch.call({ then: true })",
  "const p = Promise.reject(1); p.then = function (a, b) { console.log('then from catch', a, typeof b); return 'own'; }; p.catch(() => {})",
  // `finally` passes the value or the reason on.
  "Promise.resolve(1).finally(() => console.log('f')).then((v) => console.log('v', v))",
  "Promise.reject(2).finally(() => console.log('f')).catch((e) => console.log('e', e))",
  "Promise.resolve(1).finally(() => 99).then((v) => console.log(v))",
  "Promise.resolve(1).finally(() => { throw 'thrown in finally'; }).catch((e) => console.log(e))",
  "Promise.reject(1).finally(() => { throw 'replaces'; }).catch((e) => console.log(e))",
  "Promise.resolve(1).finally(() => Promise.reject('rejected in finally')).catch((e) => console.log(e))",
  "Promise.resolve(1).finally(() => Promise.resolve('ignored')).then((v) => console.log(v))",
  "Promise.resolve(1).finally((x) => console.log('arg', x))",
  "Promise.reject(1).finally((x) => console.log('arg', x)).catch(() => {})",
  "Promise.resolve(1).finally(5).then((v) => console.log(v))",
  "Promise.reject(1).finally(5).catch((e) => console.log(e))",
  "Promise.resolve(1).finally(() => console.log('f')).then((v) => console.log('v', v)); Promise.resolve().then(() => console.log(1)).then(() => console.log(2)).then(() => console.log(3)).then(() => console.log(4)).then(() => console.log(5))",
  "Promise.reject(1).finally(() => console.log('f')).catch((e) => console.log('e', e)); Promise.resolve().then(() => console.log(1)).then(() => console.log(2)).then(() => console.log(3)).then(() => console.log(4)).then(() => console.log(5))",
  "Promise.resolve(1).finally(() => new Promise((r) => r('later'))).then((v) => console.log(v)); Promise.resolve().then(() => console.log(1)).then(() => console.log(2)).then(() => console.log(3)).then(() => console.log(4)).then(() => console.log(5)).then(() => console.log(6))",
  "Promise.prototype.finally.call({ then: (a, b) => [a.length, b.length, a.name, typeof a, a === b].join() }, () => 1)",
  "Promise.prototype.finally.call({ then: (a, b) => [a, b].join() }, 5)",
  "Promise.prototype.finally.call(1)",
  "Promise.prototype.finally.call('x')",
  "Promise.prototype.finally.call(undefined)",
  "Promise.prototype.finally.call({})",
  "const p = Promise.resolve(1); p.constructor = 5; p.finally()",
  "Promise.resolve(1).finally(() => console.log('a')).finally(() => console.log('b')).then((v) => console.log(v))",
  "Promise.resolve('v').finally(function () { 'use strict'; console.log(this); })",
  "Promise.prototype.finally.call({ then(f) { return f('value'); } }, () => 'ignored')",
  // `Promise.reject`, `withResolvers` and `try`.
  "Promise.reject(1).catch((e) => console.log('r', e))",
  "Promise.reject(Promise.resolve(1)).catch((e) => console.log(e instanceof Promise))",
  "Promise.reject.call(1, 2)",
  "Promise.reject.call({}, 2)",
  "Promise.reject.call(undefined, 2)",
  "const w = Promise.withResolvers(); w.promise.then((v) => console.log('resolved', v)); console.log(Object.keys(w).join(), typeof w.resolve); w.resolve(7)",
  "const w = Promise.withResolvers(); w.promise.catch((e) => console.log('rejected', e)); w.reject('why'); w.resolve('too late')",
  "const w = Promise.withResolvers(); console.log(w.promise instanceof Promise, w.resolve.length, w.reject.name === '')",
  "const w = Promise.withResolvers(); w.resolve(w.promise); w.promise.catch((e) => console.log(e.message))",
  "Promise.withResolvers.call(1)",
  "Promise.withResolvers.call({})",
  "Promise.try(() => 5).then((v) => console.log(v))",
  "Promise.try((a, b) => a + b, 2, 3).then((v) => console.log(v))",
  "Promise.try(() => { throw 'tried'; }).catch((e) => console.log(e))",
  "let order = []; Promise.try(() => order.push('sync')); order.push('after'); order.join()",
  "Promise.try(() => Promise.resolve('inner')).then((v) => console.log(v))",
  "Promise.try(5).catch((e) => console.log(String(e)))",
  "Promise.try().catch((e) => console.log(String(e)))",
  "Promise.try('abc').catch((e) => console.log(String(e)))",
  "Promise.try.call(1)",
  "Promise.try.call({}, () => 1)",
  // `Promise.all`.
  "Promise.all([1, Promise.resolve(2), new Promise((r) => r(3))]).then((v) => console.log('all', v))",
  "Promise.all([]).then((v) => console.log('empty', v)); Promise.resolve().then(() => console.log(1)).then(() => console.log(2))",
  "Promise.all([1, 2]).then((v) => console.log('all', v)); Promise.resolve().then(() => console.log(1)).then(() => console.log(2)).then(() => console.log(3)).then(() => console.log(4))",
  "Promise.all([Promise.reject('first'), Promise.reject('second')]).catch((e) => console.log(e))",
  "Promise.all([1, Promise.reject('bad'), 3]).then(() => console.log('no'), (e) => console.log('e', e))",
  "Promise.all('ab').then((v) => console.log(v))",
  "const holes = [1]; holes[2] = 3; Promise.all(holes).then((v) => console.log(v))",
  "Promise.all([{ then(r) { r('thenable'); } }, 2]).then((v) => console.log(v))",
  "let r1; let r2; const a = new Promise((r) => { r1 = r; }); const b = new Promise((r) => { r2 = r; }); Promise.all([a, b]).then((v) => console.log(v)); r2('second'); r1('first')",
  "Promise.all(5).catch((e) => console.log(String(e)))",
  "Promise.all().catch((e) => console.log(String(e)))",
  "Promise.all(null).catch((e) => console.log(String(e)))",
  "Promise.all(true).catch((e) => console.log(String(e)))",
  "Promise.all({}).catch((e) => console.log(String(e)))",
  "Promise.all({ length: 1, 0: 1 }).catch((e) => console.log(String(e)))",
  "Promise.all(() => 1).catch((e) => console.log(String(e)))",
  "Promise.all(1.5).catch((e) => console.log(String(e)))",
  "Promise.all(Promise.resolve([1])).catch((e) => console.log(String(e)))",
  "Promise.all(new Error('x')).catch((e) => console.log(String(e)))",
  "Promise.all(Math).catch((e) => console.log(String(e)))",
  "Promise.all(Object.create(null)).catch((e) => console.log(String(e)))",
  "let r; try { Promise.all(5); r = 'no throw'; } catch (e) { r = 'threw'; } r",
  "Promise.all.call(1, [])",
  "Promise.all.call({}, [])",
  "Promise.all.call(undefined, [])",
  "Promise.resolve = 5; Promise.all([1]).catch((e) => console.log(String(e)))",
  "Promise.resolve = undefined; Promise.race([]).catch((e) => console.log(String(e)))",
  "const saved = Promise.resolve; Promise.resolve = function (v) { console.log('custom resolve', v); return saved.call(this, v); }; Promise.all([1, 2]).then((v) => console.log(v))",
  "const arr = [1, 2]; const saved = Promise.resolve; Promise.resolve = function (v) { if (arr.length < 4) arr.push(v * 10); return saved.call(this, v); }; Promise.all(arr).then((v) => console.log(v))",
  "const fns = []; const p = Promise.resolve(1); p.then = function (a, b) { fns.push(a, b); }; Promise.all([p, p]); console.log(fns.length, fns[0] === fns[2], fns[1] === fns[3], fns[0].name, fns[0].length)",
  "const fns = []; const p = Promise.resolve(1); p.then = function (a, b) { fns.push(a); }; Promise.all([p, p]).then((v) => console.log(v)); fns[1]('b'); fns[1]('again'); fns[0]('a')",
  "const p = Promise.resolve(1); p.then = 5; Promise.all([p]).catch((e) => console.log(String(e)))",
  "const p = Promise.resolve(1); p.then = function () { throw 'then throws'; }; Promise.all([p]).catch((e) => console.log(e))",
  "Promise.all([1, 2, 3].map((x) => new Promise((r) => r(x * 2)))).then((v) => console.log(v.join('+')))",
  "Promise.all([Promise.resolve(1), Promise.reject(2)]).catch((e) => console.log('caught', e)); Promise.resolve().then(() => console.log(1)).then(() => console.log(2)).then(() => console.log(3))",
  // `Promise.allSettled`.
  "Promise.allSettled([1, Promise.reject(2), Promise.resolve(3)]).then((v) => console.log(v))",
  "Promise.allSettled([]).then((v) => console.log(v))",
  "Promise.allSettled([Promise.reject(new Error('e'))]).then((v) => console.log(v[0].status, v[0].reason.message, Object.keys(v[0]).join()))",
  "Promise.allSettled(7).catch((e) => console.log(String(e)))",
  "Promise.allSettled.call(1, [])",
  "const fns = []; const p = Promise.resolve(1); p.then = function (a, b) { fns.push(a, b); }; Promise.allSettled([p]).then((v) => console.log(v)); fns[1]('rejected first'); fns[0]('ignored')",
  "Promise.allSettled([1, 2]).then((v) => console.log('settled')); Promise.resolve().then(() => console.log(1)).then(() => console.log(2)).then(() => console.log(3))",
  // `Promise.any` and `AggregateError`.
  "Promise.any([Promise.reject(1), Promise.resolve(2), Promise.resolve(3)]).then((v) => console.log(v))",
  "Promise.any([Promise.reject(1), Promise.reject(2)]).catch((e) => console.log(e))",
  "Promise.any([Promise.reject(1), Promise.reject(2)]).catch((e) => console.log(e.name, e.message, e.errors, e instanceof AggregateError, e instanceof Error))",
  "Promise.any([]).catch((e) => console.log(e))",
  "Promise.any([]).catch((e) => console.log(String(e), e.errors.length))",
  "Promise.any([Promise.reject(1)]).catch((e) => console.log(Object.getOwnPropertyNames(e).join(), Object.keys(e).length))",
  "Promise.any([Promise.reject(1)]).catch((e) => e.stack)",
  "Promise.any([Promise.reject(1)]).catch((e) => console.log(e.stack))",
  "Promise.any(5).catch((e) => console.log(String(e)))",
  "Promise.any.call(1, [])",
  "Promise.any('xy').then((v) => console.log(v))",
  "Promise.any([new Promise(() => {}), Promise.reject(1)]).then(() => console.log('never'))",
  "let rejectLater; Promise.any([new Promise((r, j) => { rejectLater = j; }), Promise.reject('a')]).catch((e) => console.log(e.errors)); rejectLater('b')",
  "new AggregateError([1, 2], 'm').errors",
  "const e = new AggregateError([1, 2], 'm'); [e.message, e.name, String(e), e.errors.length].join()",
  "Object.getOwnPropertyNames(new AggregateError([1], 'm')).join()",
  "Object.getOwnPropertyNames(new AggregateError([1])).join()",
  "Object.getOwnPropertyNames(new AggregateError([1], 'm', { cause: 1 })).join()",
  "new AggregateError('ab').errors",
  "AggregateError([1]).errors",
  "String(new AggregateError([]))",
  "new AggregateError(5)",
  "new AggregateError()",
  "new AggregateError(null)",
  "new AggregateError({})",
  "console.log(new AggregateError([1, new Error('in')], 'agg'))",
  "console.log(new AggregateError([]))",
  "console.log({ e: new AggregateError([1], 'x') })",
  "[AggregateError.name, AggregateError.length, AggregateError.prototype.name, Object.getPrototypeOf(AggregateError) === Error, Object.getPrototypeOf(AggregateError.prototype) === Error.prototype].join()",
  "Object.prototype.toString.call(new AggregateError([]))",
  "let e = new AggregateError([1]); e.errors = 'not an array'; console.log(e)",
  "let e = new Error('plain'); e.errors = [1, 2]; console.log(e)",
  "throw new AggregateError([1], 'top')",
  // `Promise.race`.
  "Promise.race([new Promise(() => {}), Promise.resolve('r')]).then((v) => console.log('race', v))",
  "Promise.race([Promise.reject('first'), Promise.resolve('second')]).catch((e) => console.log('e', e))",
  "Promise.race([1, 2]).then((v) => console.log(v))",
  "Promise.race([]).then(() => console.log('never')); 'pending'",
  "Promise.race('q').then((v) => console.log(v))",
  "Promise.race(undefined).catch((e) => console.log(String(e)))",
  "Promise.race.call(1, [])",
  "const fns = []; const p = Promise.resolve(1); p.then = function (a, b) { fns.push(a, b); }; Promise.race([p, p]); console.log(fns[0] === fns[2], fns[1] === fns[3], fns[0].name === '', fns[0].length)",
  "let r1; const slow = new Promise((r) => { r1 = r; }); Promise.race([slow, new Promise((r) => r('fast'))]).then((v) => console.log(v)); r1('slow')",
  // `queueMicrotask`.
  "queueMicrotask(() => console.log('micro')); console.log('sync')",
  "Promise.resolve().then(() => console.log('p1')); queueMicrotask(() => console.log('q1')); Promise.resolve().then(() => console.log('p2')); queueMicrotask(() => console.log('q2'))",
  "queueMicrotask(() => { console.log('outer'); queueMicrotask(() => console.log('inner')); Promise.resolve().then(() => console.log('promise in micro')); }); queueMicrotask(() => console.log('second'))",
  "Promise.resolve().then(() => { queueMicrotask(() => console.log('q from then')); }).then(() => console.log('then 2'))",
  "queueMicrotask(function () { 'use strict'; console.log(this); })",
  "queueMicrotask((x) => console.log(x))",
  "[typeof queueMicrotask, queueMicrotask.length, queueMicrotask.name].join()",
  "queueMicrotask(() => 1) === undefined",
  "queueMicrotask(() => { throw new Error('in micro'); }); queueMicrotask(() => console.log('dropped')); console.log('sync')",
  "console.log('a'); queueMicrotask(() => { throw 'plain'; }); Promise.resolve().then(() => console.log('dropped too'))",
  "queueMicrotask(() => { null.z; })",
  "let n = 0; function tick() { if (n < 5) { n++; queueMicrotask(tick); } else console.log('ticks', n); } tick()",
  "queueMicrotask(() => { try { throw 1; } catch (e) { console.log('caught inside', e); } })",
  "queueMicrotask(() => console.log('then error')); throw new Error('script')",
  // Rejections nobody handles.
  "Promise.reject(1)",
  "Promise.reject(new Error('unhandled')); 5",
  "Promise.reject(new TypeError('typed')); console.log('logged first')",
  "Promise.reject('a'); Promise.reject('b')",
  "const p = Promise.reject('late'); Promise.resolve().then(() => Promise.resolve()).then(() => p.catch((e) => console.log('handled late', e)))",
  "const p = Promise.reject('late'); queueMicrotask(() => p.catch((e) => console.log('handled in micro', e)))",
  "Promise.reject(1).then((v) => v)",
  "Promise.resolve().then(() => { throw new RangeError('in then'); })",
  "new Promise((r, j) => j({ k: 1 }))",
  "Promise.reject([1, 2])",
  "Promise.reject(null)",
  "Promise.reject(undefined)",
  "const p = Promise.reject(1); p.then(() => {}); p.then(() => {}, () => {})",
  "const p = Promise.reject(1); p.catch(() => {}); p.then(() => 'unhandled derived')",
  "Promise.reject(1); throw 'script first'",
  "Promise.any([Promise.reject(1)])",
  "Promise.all([Promise.reject('all fails')])",
  "Promise.allSettled([Promise.reject('fine')]).then((v) => console.log(v[0].status))",
  "Promise.race([Promise.reject('race fails'), Promise.reject('second')])",
  "Promise.reject(1).finally(() => {})",
  "const w = Promise.withResolvers(); w.reject('never handled')",
  "queueMicrotask(() => { throw 'micro wins'; }); Promise.reject('rejection loses')",
  // What `console.log` shows.
  "console.log(Promise.resolve(1), new Promise(() => {}), Promise.resolve(undefined))",
  "const r = Promise.reject(new Error('x')); r.catch(() => {}); console.log(r)",
  "const r = Promise.reject(5); r.catch(() => {}); console.log(r)",
  "const r = Promise.reject('s'); r.catch(() => {}); console.log(r)",
  "console.log(Promise.resolve('str'), Promise.resolve(null), Promise.resolve([1, 2]), Promise.resolve({ a: 1 }))",
  "console.log(Promise.resolve({ a: [1, { b: Promise.resolve(2) }] }))",
  "const p = Promise.resolve(1); p.x = 1; p.y = 'two'; console.log(p)",
  "const p = new Promise(() => {}); p.tag = 'pending one'; console.log(p)",
  "console.log({ a: { b: { c: Promise.resolve(1) } } })",
  "console.log({ a: { b: Promise.resolve({ c: { d: 1 } }) } })",
  "console.log(Promise.resolve('x'.repeat(80)))",
  "console.log([Promise.resolve(1), Promise.resolve(2), Promise.resolve(3), Promise.resolve(4), Promise.resolve(5), Promise.resolve(6), Promise.resolve(7)])",
  "const p = Promise.resolve(3); Object.setPrototypeOf(p, null); console.log(p)",
  "const p = Promise.resolve(3); Object.setPrototypeOf(p, {}); console.log(p)",
  "const p = Promise.resolve(3); Object.setPrototypeOf(p, {}); p.k = 1; console.log(p)",
  "function F() {} const p = Promise.resolve(3); Object.setPrototypeOf(p, F.prototype); console.log(p)",
  "const p = Promise.resolve(3); Object.setPrototypeOf(p, Object.create(Promise.prototype)); console.log(p)",
  "const o = {}; const p = Promise.resolve(o); o.p = p; console.log(p)",
  "const p = Promise.resolve(1); console.log('%s and %o', p, p)",
  "let r; const p = new Promise((res) => { r = res; }); console.log(p); r('done'); console.log(p)",
  "const p = Promise.resolve().then(() => 'later'); console.log(p); p.then(() => console.log(p))",
  "console.log(Promise.resolve(Promise.resolve(1)))",
  "console.log(new Promise((r) => r(Promise.resolve(1))))",
  "const p = Promise.reject(Promise.resolve(1)); p.catch(() => {}); console.log(p)",
  "console.log([new Promise(() => {})])",
  "console.log({ a: { b: { c: [], d: {}, e: [1], f: Promise.resolve([]) } } })",
  "const p = Promise.resolve(1); Object.defineProperty(p, 'g', { get() { return 1; }, enumerable: true }); console.log(p)",
  "console.log(Promise)",
  "console.log(Promise.prototype)",
  "console.log(Promise.resolve)",
  "console.log(queueMicrotask)",
  "Object.prototype.toString.call(Promise.resolve())",
  "Object.prototype.toString.call(Promise.prototype)",
  "String(Promise.resolve())",
  "`${Promise.resolve(1)}`",
  "'' + Promise.resolve(1)",
  "JSON.stringify(Promise.resolve(1))",
  "JSON.stringify({ p: Promise.resolve(1) })",
  "Promise.resolve(1)",
  "const p = Promise.resolve(1); p.k = 2; p",
  "[Promise.resolve(1)]",
  "Promise.resolve(1).then",
  "typeof Promise.resolve(1).then",
  "Promise.resolve(1) == '[object Promise]'",
  "const p = Promise.resolve(); p === p.then(() => {})",
  "Object.getOwnPropertyNames(Promise.resolve(1)).length",
  "Object.getPrototypeOf(Promise.prototype) === Object.prototype",
  // Long chains, many reactions, and errors inside jobs.
  "let p = Promise.resolve(0); for (let i = 0; i < 1000; i++) { p = p.then((v) => v + 1); } p.then((v) => console.log(v))",
  "const p = Promise.resolve('shared'); let count = 0; for (let i = 0; i < 500; i++) { p.then(() => { count++; }); } Promise.resolve().then(() => console.log(count))",
  "let depth = 0; function nest(n) { return n === 0 ? Promise.resolve('bottom') : Promise.resolve().then(() => nest(n - 1)); } nest(50).then((v) => console.log(v))",
  "let log = ''; function step(i) { return new Promise((r) => { log += i; r(i); }); } step(1).then(() => step(2)).then(() => step(3)).then(() => console.log(log))",
  "const results = []; const ps = [3, 1, 2].map((n) => new Promise((r) => { let p = Promise.resolve(); for (let i = 0; i < n; i++) p = p.then(() => {}); p.then(() => { results.push(n); r(n); }); })); Promise.all(ps).then((v) => console.log(v, results))",
  "const order = []; const a = Promise.resolve().then(() => order.push('a')); const b = a.then(() => order.push('b')); Promise.race([b, a]).then(() => order.push('race')); Promise.all([a, b]).then(() => console.log(order.join()))",
  "Promise.resolve().then(() => console.log(undefinedName)).catch((e) => console.log(e.name))",
  "Promise.resolve().then(() => JSON.parse('{')).catch((e) => console.log(e.name))",
  "Promise.resolve().then(() => [].reduce((a, b) => a)).catch((e) => console.log(e.message))",
  "Promise.resolve(2).then(Math.sqrt).then((v) => console.log(v))",
  "Promise.resolve(' x ').then(String.prototype.trim).catch((e) => console.log(e.name))",
  "Promise.resolve([3, 1, 2]).then((a) => a.sort()).then((a) => console.log(a))",
  "Promise.resolve('a-b').then((s) => s.split('-')).then((parts) => console.log(parts.length))",
  "const p = Promise.resolve(); let i = 0; const loop = () => { if (++i < 100) return p.then(loop); return i; }; loop().then((v) => console.log(v))",
  "function F() { this.v = 1; } Promise.resolve(new F()).then((o) => console.log(o.v, o instanceof F))",
  "Promise.resolve().then(() => { const o = {}; o.self = o; return o; }).then((o) => console.log(o.self === o))",
  "const p = new Promise((r) => r(1)); p.then((v) => { p.then((w) => console.log('registered late', w)); console.log('first', v); })",
  "let s = ''; const a = Promise.resolve(); a.then(() => { s += '1'; a.then(() => { s += '3'; }); }).then(() => { s += '4'; }); a.then(() => { s += '2'; }); Promise.resolve().then(() => {}).then(() => {}).then(() => console.log(s))",
  // Syntax.
  "Promise.resolve(1).then((v) => { console.log(v) }",
  "new Promise((r) => r(1)).then(v =>\n  console.log(v)\n)\nconsole.log('multi line')",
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
  const sandbox = { console: { log, info: log, warn: log, error: log, debug: log } };
  const context = vm.createContext(sandbox, { microtaskMode: "afterEvaluate" });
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
