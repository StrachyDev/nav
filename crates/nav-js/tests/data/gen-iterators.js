// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-iterators.js > tests/data/iterators.tsv
// Generates tests/data/iterators.tsv: the iterator objects of maps, sets,
// arrays and `String.prototype.matchAll`, their `next`, their state shared
// with `for...of`, spread and destructuring, the collection changing under
// them, exhaustion, wrong receivers, tags, prototypes and `console.log`.
// Run by Node.js in a fresh realm each, its microtasks drained after the
// script, with the harness of tests/data/gen-async.js.
const util = require("util");
const vm = require("vm");

const cases = [
  // `next` of map and set iterators.
  "let m = new Map([[1, 'a'], [2, 'b']]); let it = m.keys(); [it.next(), it.next(), it.next(), it.next()]",
  "let m = new Map([[1, 'a'], [2, 'b']]); let it = m.values(); [it.next(), it.next(), it.next()]",
  "let m = new Map([[1, 'a'], [2, 'b']]); let it = m.entries(); [it.next(), it.next(), it.next()]",
  "let s = new Set(['x', 'y']); let it = s.values(); [it.next(), it.next(), it.next()]",
  "let s = new Set(['x', 'y']); let it = s.keys(); [it.next(), it.next(), it.next()]",
  "let s = new Set(['x', 'y']); let it = s.entries(); [it.next(), it.next(), it.next()]",
  "let it = new Map().entries(); [it.next(), it.next()]",
  "let it = new Set([1]).values(); it.next() === it.next()",
  "Object.keys(new Set([1]).values().next())",
  "let r = new Map([[1, 2]]).entries().next(); [Array.isArray(r.value), r.value.length, Object.getPrototypeOf(r) === Object.prototype]",
  "Set.prototype.keys === Set.prototype.values", "Map.prototype.keys === Map.prototype.values", "[Map.prototype.keys.name, Map.prototype.entries.length, Set.prototype.keys.name]",
  "let m = new Map([[NaN, 1], [-0, 2]]); [...m.keys()].map((k) => 1 / k === -Infinity ? '-0' : String(k))",
  "let s = new Set([undefined, null]); let it = s.values(); [it.next().value, it.next().value, it.next().done]",
  // The collection changing under an iterator.
  "let m = new Map([[1, 1]]); let it = m.keys(); m.set(2, 2); [...it]",
  "let m = new Map([[1, 1], [2, 2], [3, 3]]); let it = m.keys(); it.next(); m.delete(2); [...it]",
  "let m = new Map([[1, 1], [2, 2], [3, 3]]); let it = m.keys(); it.next(); it.next(); m.delete(1); [...it]",
  "let m = new Map([[1, 1], [2, 2]]); let it = m.keys(); it.next(); m.delete(1); m.set(1, 1); [...it]",
  "let m = new Map([[1, 1], [2, 2]]); let it = m.entries(); it.next(); m.set(1, 'new'); m.set(2, 'two'); [...it]",
  "let s = new Set([1, 2, 3]); let it = s.values(); it.next(); s.clear(); [it.next(), s.size]",
  "let s = new Set([1, 2, 3]); let it = s.values(); it.next(); s.clear(); s.add(9); [...it]",
  "let s = new Set([1, 2]); let it = s.values(); s.clear(); s.add(3); s.add(4); [...it]",
  "let m = new Map([[1, 1], [2, 2]]); let it = m.keys(); it.next(); it.next(); it.next(); m.set(3, 3); [it.next(), [...it]]",
  "let m = new Map([[1, 1], [2, 2]]); let it = m.entries(); it.next(); m.delete(2); let r = it.next(); m.set(2, 2); [r, it.next()]",
  "let s = new Set([1, 2]); let it = s.values(); for (const x of it) {} s.add(3); it.next()",
  "let s = new Set(); for (let i = 0; i < 50; i++) s.add(i); let it = s.values(); for (let i = 0; i < 10; i++) it.next(); for (let i = 0; i < 45; i++) s.delete(i); [...it]",
  "let s = new Set(); for (let i = 0; i < 60; i++) s.add(i); let it = s.values(); it.next(); for (let i = 1; i < 55; i++) s.delete(i); s.add('late'); [...it]",
  "let m = new Map(); for (let i = 0; i < 40; i++) m.set(i, i); let a = m.keys(); let b = m.values(); for (let i = 0; i < 20; i++) a.next(); for (let i = 0; i < 38; i++) m.delete(i); [[...a], [...b]]",
  "let m = new Map(); for (let i = 0; i < 40; i++) m.set(i, i); let its = [m.keys(), m.keys(), m.keys()]; its[1].next(); for (let i = 0; i < 39; i++) m.delete(i); m.set('x', 0); its.map((it) => [...it].join())",
  "let s = new Set([1, 2, 3]); let a = s.values(); [...a]; let b = s.values(); a = null; for (let i = 4; i < 40; i++) s.add(i); for (let i = 1; i < 35; i++) s.delete(i); [...b]",
  "let s = new Set([1, 2, 3]); let a = s.values(); a.next(); let b = s.values(); a = undefined; for (let i = 0; i < 20; i++) { s.add('t' + i); s.delete('t' + i); } [...b]",
  "let s = new Set([0]); let it = s.values(); let out = []; for (let i = 0; i < 5; i++) { let r = it.next(); out.push(r.value); s.delete(r.value); s.add(r.value + 1); } out",
  "let m = new Map([[1, 'a']]); let it = m.values(); m.set(1, 'b'); it.next().value",
  // State shared between `for...of`, spread, destructuring and `next`.
  "let s = new Set([1, 2, 3]); let it = s.values(); for (const x of it) { if (x === 1) break; } [it.next(), [...it]]",
  "let s = new Set([1, 2, 3]); let it = s.values(); for (const x of it) {} it.next()",
  "let s = new Set([1, 2, 3, 4]); let it = s.values(); let out = []; for (const x of it) { for (const y of it) out.push(x + ':' + y); } out",
  "let s = new Set([1, 2, 3, 4, 5]); let it = s.values(); let out = []; for (const x of it) { out.push(x, it.next().value); } out",
  "let s = new Set([1, 2, 3]); let it = s.values(); it.next(); [...it]",
  "let s = new Set([1, 2, 3]); let it = s.values(); const [a] = it; [a, it.next()]",
  "let s = new Set([1, 2, 3, 4]); let it = s.values(); const [a, , c] = it; [a, c, it.next()]",
  "let s = new Set([1, 2, 3]); let it = s.values(); const [a, ...rest] = it; [a, rest, it.next()]",
  "let s = new Set([undefined, 1, 2, 3]); let it = s.values(); const [a = it.next().value, b] = it; [a, b, it.next()]",
  "let s = new Set([1, 2, 3, 4]); let it = s.values(); let o = {}; for (o[it.next().value] of it); JSON.stringify(o)",
  "let m = new Map([['a', 1], ['b', 2]]); let out = []; for (const [k, v] of m.entries()) out.push(k + v); out",
  "let m = new Map([['a', 1], ['b', 2]]); let out = []; for (const k of m.keys()) out.push(k); for (const v of m.values()) out.push(v); out",
  "let s = new Set([1, 2, 3]); let it = s.values(); let x, y; [x, y] = it; [x, y, it.next().value]",
  "let s = new Set([1, 2, 3]); let it = s.values(); let o = {}; [o.a, o.b] = it; [o.a, o.b, it.next().value]",
  "let s = new Set([1, 2, 3]); let it = s.values(); function f() { for (const x of it) if (x === 2) return x; } [f(), it.next().value]",
  "let s = new Set([1, 2, 3]); let it = s.values(); try { for (const x of it) throw x; } catch (e) {} [...it]",
  "let it = new Set([1, 2]).values(); [...it, ...it]",
  "let it = new Map([[1, 2]]).entries(); const [[k, v]] = it; [k, v, it.next().done]",
  "let it = [1, 2, 3].values(); const {0: a, length} = [...it]; [a, length]",
  "let s = new Set(['a', 'b', 'c']); let it = s.values(); let out = []; outer: for (const x of it) { for (const y of [1, 2]) { if (y === 2) continue outer; out.push(x + y); } } out",
  "let s = new Set([1, 2]); let fs = []; for (const x of s.values()) fs.push(() => x); fs.map((f) => f())",
  "let s = new Set([1, 2, 3]); let it = s.values(); let [a, b] = [it.next().value, ...it]; [a, b]",
  "const c = 0; let it = new Set([1, 2, 3]).values(); let a; let e; try { [a, c] = it; } catch (error) { e = String(error); } [a, e, it.next().value]",
  "let it = new Set([1, 2, 3]).values(); let e; try { [x, y] = it; } catch (error) { e = String(error); } let x, y; [e, it.next().value]",
  "let x = 1, y = 2; [x, y] = [y, x]; [x, y]", "let a, b; [a, b] = 'xy'; a + b", "let x; [x] = new Map([[1, 2]]); x", "let a, b; [a, b] = new Map([[1, 2]]).keys(); [a, b]",
  "let a, r; [a, ...r] = [1, 2, 3].values(); [a, r]", "let s = new Set([1, 2]); let a, b; [a, b] = [...s, 3]; [a, b]",
  // What the last element runs comes after the last step.
  "let it = new Set([1, undefined, 3]).values(); const [a, b = it.next().value] = it; [a, b, it.next()]",
  "let it = new Set([1, 2, 3, 4]).values(); const [a, {length}] = it; [a, length, it.next().value]",
  "let it = new Set([1, 2, 3, 4]).values(); const [a, ...[b, c = it.next()]] = it; [a, b, c]",
  "let it = new Set([1, 2, 3, 4]).values(); let o = {set p(v) { this.seen = [v, it.next().value]; }}; let a; [a, o.p] = it; [a, o.seen, it.next().value]",
  "let arr = [1]; const [a, b = arr.push(5, 6)] = arr; [a, b, arr.length]", "let it = new Set([undefined, 2, 3]).values(); const [a = 'd', b] = it; [a, b, it.next().value]",
  "let p = [undefined]; let x, y; [x = 0, y = 'y'] = p; [x, y]", "let log = []; const [{v}, b = log.push('b')] = [{get v() { log.push('v'); return 1; }}]; [v, b, log]",
  "let log = []; let o = {set p(x) { log.push('p' + x); }}; [o.p, o.p] = [1, 2]; log", "const c = 0; let it = new Set([undefined, 2, 3]).values(); let a; try { [a = 1, c] = it; } catch (e) {} [a, it.next().value]", "let arr = []; const [x, [y = arr.push(1)] = [undefined]] = arr; [x, y, arr]",
  "let m = new Map([[1, {v: 1}], [2, {v: 2}]]); let out = []; for (const [k, {v}] of m) { out.push(k + v); m.delete(2); } out",
  "let pairs = [[1, {get v() { pairs.push([9, {v: 9}]); return 1; }}]]; let out = []; for (const [k, {v}] of pairs) { out.push(k + v); if (out.length > 3) break; } out",
  // Exhaustion.
  "let a = [1]; let it = a.values(); it.next(); it.next(); a.push(2); it.next()",
  "let m = new Map([[1, 1]]); let it = m.keys(); [...it]; m.set(2, 2); [...it]",
  "let it = new Set([1]).values(); [...it]; [...it]",
  "let it = 'ab'.matchAll(/./g); [...it].length + [...it].length",
  // Wrong receivers.
  "Object.getPrototypeOf(new Map().keys()).next.call({})", "Object.getPrototypeOf([].keys()).next.call(new Map().keys())",
  "Object.getPrototypeOf(new Set().keys()).next.call(1)", "Object.getPrototypeOf(new Map().keys()).next.call(new Set().values())",
  "Object.getPrototypeOf(new Map().keys()).next.call(Object.getPrototypeOf(new Map().keys()))", "Object.getPrototypeOf(new Map().keys()).next.call(function f() {})",
  "Object.getPrototypeOf(new Map().keys()).next.call(new Error('e'))", "Object.getPrototypeOf(new Map().keys()).next.call(null)",
  "Object.getPrototypeOf(new Map().keys()).next.call('str')", "Object.getPrototypeOf(new Set().keys()).next.call(undefined)",
  "Object.getPrototypeOf('a'.matchAll(/a/g)).next.call([])", "Object.getPrototypeOf('a'.matchAll(/a/g)).next.call(new Map().keys())",
  "Object.getPrototypeOf([].keys()).next.call('a'.matchAll(/a/g))", "Object.getPrototypeOf([].keys()).next.call(new Map())",
  "let next = new Set([1]).values().next; next()", "Object.getPrototypeOf([].values()).next.call([1].entries())",
  "Map.prototype.keys.call({})", "Set.prototype.entries.call(new Map())", "Map.prototype.values.call(new Map().keys())", "Set.prototype.values.call(1)",
  "Map.prototype.get.call(new Map().keys())", "RegExp.prototype.exec.call(new Map().keys())", "new Promise(new Map().keys())", "Promise.resolve.call(new Map().keys())",
  "Map.prototype.get.call(Object.getPrototypeOf(new Map().keys()))", "Map.prototype.get.call(Object.getPrototypeOf(Object.getPrototypeOf(new Map().keys())))",
  "Array.prototype.values.call(null)", "Array.prototype.keys.call(undefined)", "Array.prototype.entries.call(null)",
  "[...Object.getPrototypeOf(new Set().values())]", "const [a] = Object.getPrototypeOf(new Map().keys())", "for (const x of Object.getPrototypeOf([].values())) {}",
  "new Set(Object.getPrototypeOf([].values()))", "Array.from(Object.getPrototypeOf([].values()))",
  "Promise.all(Object.getPrototypeOf([].values())).catch((e) => console.log(e.message))",
  "[...Map.prototype]", "[...Set.prototype]", "for (const x of Map.prototype) {}",
  // Values V8 describes in its messages without running code.
  "class A extends new Map().keys() {}", "class A extends Object.getPrototypeOf([].values()) {}", "class A extends [] {}", "class A extends [1, 2] {}",
  "class A extends new RegExp('a') {}", "class A extends new Error('x') {}", "class A extends Object.create(null) {}", "class A extends Map.prototype {}",
  "class A extends Array.prototype {}", "class A extends ({toString() { return 'x'; }}) {}", "class A extends Object.create(Array.prototype) {}",
  "let o = {}; o.constructor = function F() {}; class A extends o {}", "RegExp.prototype.exec.call({constructor: function F() {}})",
  "let it = new Map().keys(); Object.defineProperty(it, 'constructor', {value: function G() {}}); Map.prototype.get.call(it)",
  // Tags and conversions.
  "[new Map().keys(), new Set().values(), [].keys(), 'a'.matchAll(/a/g)].map((x) => Object.prototype.toString.call(x))",
  "Object.prototype.toString.call(Object.getPrototypeOf(new Map().keys()))", "Object.prototype.toString.call(Object.getPrototypeOf(Object.getPrototypeOf(new Map().keys())))",
  "Object.prototype.toString.call(Object.getPrototypeOf('a'.matchAll(/a/g)))", "Object.prototype.toString.call(Object.getPrototypeOf([].entries()))",
  "String(new Map().keys())", "'' + [].keys()", "`${new Set().values()}`", "new Set([1]).values() + 1", "[].keys().toString()",
  "JSON.stringify({a: new Map().entries()})", "let it = [1].values(); it.foo = 1; JSON.stringify(it)", "let out = []; for (const k in [1].values()) out.push(k); out",
  "let it = [1].entries(); it.x = 1; Object.keys(it)", "typeof new Map().keys()", "new Map().keys() instanceof Object", "Array.isArray([].keys())",
  "let it = new Set([1]).values(); let m = new Map([[it, 'it']]); [m.get(it), new Set([it, it]).size]",
  // Prototypes.
  "Object.getPrototypeOf(new Map().keys()) === Object.getPrototypeOf(new Map().entries())", "Object.getPrototypeOf(new Map().keys()) === Object.getPrototypeOf(new Set().keys())",
  "Object.getPrototypeOf(Object.getPrototypeOf(new Map().keys())) === Object.getPrototypeOf(Object.getPrototypeOf([].values()))",
  "Object.getPrototypeOf(Object.getPrototypeOf(new Set().values())) === Object.getPrototypeOf(Object.getPrototypeOf('a'.matchAll(/a/g)))",
  "Object.getPrototypeOf(Object.getPrototypeOf(Object.getPrototypeOf(new Map().keys()))) === Object.prototype",
  "Object.getOwnPropertyNames(Object.getPrototypeOf(new Map().keys()))", "Object.getOwnPropertyNames(Object.getPrototypeOf(new Set().keys()))",
  "Object.getOwnPropertyNames(Object.getPrototypeOf([].keys()))", "Object.getOwnPropertyNames(Object.getPrototypeOf('a'.matchAll(/a/g)))",
  "Object.getOwnPropertyNames(Object.getPrototypeOf(Object.getPrototypeOf([].keys())))",
  "Object.getOwnPropertyNames(new Map().keys())", "Object.keys(Object.getPrototypeOf(new Map().keys()))",
  "let next = Object.getPrototypeOf(new Map().keys()).next; [next.name, next.length, String(next)]",
  "let next = Object.getPrototypeOf('a'.matchAll(/a/g)).next; [next.name, next.length, String(next)]",
  "[new Map().keys().next === new Map().values().next, new Map().keys().next === new Set().keys().next, [].keys().next === [].entries().next]",
  "[new Map().keys().hasOwnProperty('next'), 'next' in new Map().keys(), Object.getPrototypeOf(new Map().keys()).hasOwnProperty('next')]",
  "[typeof [].keys().next, typeof new Map().keys().toString, [].keys === [].keys]",
  "let it = new Map().keys(); it.x = 1; [it.x, Object.keys(it)]",
  // Spread, `Array.from`, constructors and combinators over iterators.
  "[...new Map([[1, 'a'], [2, 'b']]).keys()]", "[...new Map([[1, 'a'], [2, 'b']]).entries()]", "[...new Set([3, 1]).entries()]",
  "Math.max(...[3, 1, 2].values())", "Array.from(new Map([[1, 'a']]).values())", "Array.from(new Set([5, 6]).entries(), ([k, v], i) => k + v + i)",
  "let s = new Set([1, 2, 3]); let it = s.values(); Array.from(it, (x) => x + it.next().value)",
  "let s = new Set([1, 2]); let out = Array.from(s.values(), (x) => { if (x < 5) s.add(x + 2); return x; }); out",
  "new Map(new Map([[1, 'a']]).entries())", "new Set(new Map([[1, 'a']]).keys())", "new Set([1, 2, 2, 3].values()).size",
  "new Map([['a', 1], ['b', 2]].values()).get('b')", "new Map(new Set([1]).values())", "new Map(new Set([[1, 2]]).entries())",
  "let it = new Set([1, 2]).values(); it.next(); [...new Set(it)]",
  "Object.fromEntries(new Map([['a', 1]]).entries())", "Object.fromEntries(new Map([['a', 1], ['b', 2]]))", "Object.fromEntries(new Set([['a', 1]]))",
  "Object.fromEntries([['x', 1]].values())", "Object.fromEntries('ab')", "Object.fromEntries(5)", "Object.fromEntries({})", "Object.fromEntries(new Map([['a', 1]]).keys())",
  "Object.fromEntries([1])", "Object.fromEntries(null)", "Object.fromEntries()", "Object.fromEntries([['a', 1], ['a', 2]].values())",
  "Promise.all(new Set([1, Promise.resolve(2)]).values()).then((v) => console.log(v))", "Promise.all(new Map([[1, 'a']])).then((v) => console.log(v))",
  "Promise.race(new Set([Promise.resolve('r')]).values()).then((v) => console.log(v))", "Promise.allSettled([1].values()).then((v) => console.log(v))",
  "Promise.any(new Set([Promise.reject(1), 2])).then((v) => console.log(v))", "Promise.all(new Set()).then((v) => console.log(v))",
  "new AggregateError(new Set([1, 2]).values()).errors", "new AggregateError(new Map([[1, 2]])).errors",
  "Map.groupBy([1, 2, 3].values(), (x) => x % 2)", "Map.groupBy(new Set([1, 2, 3]).values(), (x) => x > 1).get(true)",
  "function f(...args) { return args; } f(...new Set([1, 2]).values(), ...'ab'.matchAll(/./g)).map((x) => typeof x === 'object' ? x[0] + x.index : x)",
  "class A { constructor(...a) { this.a = a; } } new A(...new Map([[1, 2]]).keys()).a",
  // Array iterators.
  "[...['a', 'b'].keys()]", "[...['a', 'b'].values()]", "[...['a', 'b'].entries()]", "[...[].entries()]",
  "let a = [1, 2]; let it = a.values(); it.next(); a.push(3); [...it]", "let a = [1, 2, 3]; let it = a.keys(); it.next(); a.splice(0); [it.next(), a.push(1), it.next()]",
  "let a = [1, 2, 3, 4]; let out = []; for (const x of a.values()) { out.push(x); a.pop(); } out", "let a = [1, 2]; let out = []; for (const [i, x] of a.entries()) { out.push(i + ':' + x); if (a.length < 4) a.push(x * 10); } out",
  "let a = [1, 2, 3]; let it = a.entries(); it.next(); a.splice(0, 1); [...it]", "let a = []; a[1] = 1; [...a.entries()]", "let a = []; a[2] = 'x'; [...a.keys()]",
  "let a = [1]; let it = a.values(); a.shift(); it.next()", "let a = ['x']; let it = a.values(); a[0] = 'y'; it.next().value",
  "let a = [1, 2]; let it = a.entries(); let r = it.next(); r.value.push(9); [r.value, a]",
  "let a = [1, 2]; Object.getPrototypeOf(a.values()).next.call(a.keys())", "let it = [1, 2].values(); [Array.from(it), Array.from(it)]",
  "let a = [1, 2, 3]; let [x, ...rest] = a.values(); [x, rest]", "let a = [[1, 2], [3, 4]]; let out = []; for (const [k, v] of a.values()) out.push(k * v); out",
  // `String.prototype.matchAll`.
  "[...'a1b2c3'.matchAll(/\\d/g)].map((m) => [m[0], m.index])", "[...'aaa'.matchAll(/a*?/g)].map((m) => [m[0], m.index])",
  "[...'😀😀'.matchAll(/(?:)/gu)].map((m) => m.index)", "[...'😀😀'.matchAll(/(?:)/g)].map((m) => m.index)", "[...'😀a'.matchAll(/./gu)].map((m) => m[0])",
  "let re = /a/g; re.lastIndex = 2; [[...'aaaa'.matchAll(re)].map((m) => m.index), re.lastIndex]",
  "let re = /a/g; let it = 'aa'.matchAll(re); re.lastIndex = 5; [...it].length", "[...'aab a'.matchAll(/a/gy)].map((m) => m.index)",
  "[...'x-y'.matchAll('-')].map((m) => m.index)", "[...'a.b'.matchAll('.')].map((m) => m[0])", "[...'nullnull'.matchAll(null)].length", "[...'undefined'.matchAll()].length",
  "[...'abc'.matchAll()].map((m) => m.index)", "[...'a1'.matchAll(1)].map((m) => m.index)",
  "let it = 'ab'.matchAll(/(?<l>[a-z])/g); let r = it.next(); [r.done, r.value[0], r.value[1], r.value.index, r.value.input, r.value.groups.l, Object.getPrototypeOf(r.value.groups)]",
  "let it = 'ab'.matchAll(/(?<l>[a-z])/g); it.next(); it.next(); [it.next(), it.next()]",
  "let m = 'xay'.matchAll(/a/dg).next().value; [m.indices[0], m.length]", "[...'a-b'.matchAll(/(\\w)(-)?/g)].map((m) => m[2])",
  "'a'.matchAll(/a/)", "'a'.matchAll(/a/y)", "'a'.matchAll(new RegExp('a', 'i'))", "String.prototype.matchAll.call(null, /a/g)", "String.prototype.matchAll.call(undefined, 'a')",
  "let re = /a/g; Object.defineProperty(re, 'flags', {value: undefined}); 'a'.matchAll(re)", "let re = /a/g; re.constructor = 1; 'a'.matchAll(re)",
  "let re = /a/g; re.constructor = function F() {}; [...'aa'.matchAll(re)].length", "let re = /a/g; re.constructor = undefined; [...'aa'.matchAll(re)].length",
  "let re = /a/; Object.defineProperty(re, 'flags', {value: 'g'}); [...'aa'.matchAll(re)].length", "let re = /a/g; re.exec = () => null; [...'aa'.matchAll(re)].length",
  "let n = 0; let re = /a/g; Object.defineProperty(re, 'flags', {get() { n++; return 'g'; }}); [...'aa'.matchAll(re)]; n",
  "let re = /a/g; re.lastIndex = '1'; [...'aaa'.matchAll(re)].map((m) => m.index)",
  "'a'.matchAll(Object.create(RegExp.prototype))", "let it = 'abc'.matchAll(/./g); for (const m of it) if (m[0] === 'a') break; [...it].map((m) => m[0])",
  "let it = 'aXbX'.matchAll(/X/g); const [first] = it; [first.index, it.next().value.index]", "Array.from('a1b22'.matchAll(/\\d+/g), (m) => m[0])",
  "let s = 'ab'; let out = []; for (const m of s.matchAll(/./g)) out.push(m[0] + m.index); out", "[...'Ab'.matchAll(/a/gi)].length", "[...'a\\nb'.matchAll(/^./gm)].map((m) => m[0])",
  "let re = /a/g; [...'aa'.matchAll(re)]; re.lastIndex", "typeof 'a'.matchAll(/a/g).next",
  // `console.log`.
  "let m = new Map([[1, 'a'], [2, 'b']]); console.log(m.keys(), m.values(), m.entries())", "let s = new Set([1]); console.log(s.values(), s.keys(), s.entries())",
  "console.log([1].keys(), 'a'.matchAll(/a/g))", "let m = new Map([[1, 'a'], [2, 'b']]); console.log({a: m.keys()}, [m.entries()])",
  "let m = new Map([[1, 'a'], [2, 'b']]); let it = m.keys(); it.next(); console.log(it); it.next(); console.log(it); it.next(); console.log(it)",
  "console.log(new Map().keys(), new Set().entries())", "let m = new Map([[1, 2]]); console.log({a: {b: {c: m.keys()}}}, {a: {b: {c: {d: m.keys()}}}})",
  "let m = new Map([[{x: 1}, [1, 2]]]); console.log(m.entries(), m.keys(), m.values())", "let m = new Map([[{x: {y: {z: 1}}}, 1]]); console.log(m.keys(), {a: m.entries()})",
  "let it = new Map([['a', 1], ['b', 2]]).keys(); it.x = 1; console.log(it)", "let it = [1, 2].values(); it.x = 1; console.log(it, {it})",
  "let big = new Map(); for (let i = 0; i < 120; i++) big.set(i, i); console.log(big.keys())", "let big = new Set(); for (let i = 0; i < 103; i++) big.add(i); console.log(big.entries())",
  "let s = new Set(); for (let i = 0; i < 12; i++) s.add('item number ' + i); console.log(s.values())",
  "let m = new Map(); for (let i = 0; i < 8; i++) m.set('key' + i, {value: i}); console.log(m.entries())",
  "let m = new Map(); m.set('self', m); console.log(m.values())", "let m = new Map(); let it = m.keys(); m.set(it, 1); console.log(m, it)",
  "console.log(Object.getPrototypeOf(new Map().keys()), Object.getPrototypeOf(new Set().keys()), Object.getPrototypeOf([].keys()))",
  "console.log(Object.getPrototypeOf(Object.getPrototypeOf(new Map().keys())), Object.getPrototypeOf('a'.matchAll(/a/g)))",
  "let s = new Set([1, 2, 3]); let it = s.values(); s.delete(1); console.log(it); s.add(4); console.log(it)",
  "console.log([new Set(['a']).values(), new Map([[1, 1]]).entries()])", "console.log(new Map([[1, new Set([1]).values()]]))",
  "let it = new Map([[1, 2]]).keys(); console.log('%O', it)",
  // `for...of` over the engine's iterables, and errors.
  "let out = []; for (const x of new Set([1, 2]).entries()) out.push(x); out", "for (const x of new Map().keys()) throw 'never'; 'empty'",
  "let a = []; const [x = a.push(1, 2), y] = a; [x, y]", "let m = new Map([[1, undefined]]); const [[k, v = m.set(2, 2)], x] = m; [k, v.size, x]",
  "let a = [1, 2, 3]; Array.from(a, (x) => { a.pop(); return x; })", "let a = [1]; Array.from(a, (x) => { if (a.length < 3) a.push(x + 1); return x; })",
  "let s = new Set([1, 2]); const [a = s.add(5).size, b, c] = [undefined, ...s]; [a, b, c]",
  "async function f(m) { let out = []; for (const k of m.keys()) { await null; out.push(k); m.delete(k + 1); } return out; } f(new Map([[1, 1], [2, 2], [3, 3]])).then((v) => console.log(v))",
  "async function f(it) { for (const x of it) { await null; if (x === 1) return; } } let it = new Set([1, 2, 3]).values(); f(it).then(() => console.log([...it]))",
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

let current = null;
process.on("unhandledRejection", (reason) => {
  if (!current) throw new Error("a rejection outside any case");
  current.unhandled.push(reason);
});

// Runs `source` as `node` would, and returns its row.
async function run(source) {
  const state = { logged: [], unhandled: [] };
  current = state;
  const log = (...args) => { state.logged.push("log\t" + normalize(util.format(...args))); };
  const sandbox = {};
  const context = vm.createContext(sandbox, { microtaskMode: "afterEvaluate" });
  // A console made in the realm: a host function as a reaction would run
  // on the host's queue, after the realm's.
  sandbox.console = vm.runInContext("(log) => { const l = (...a) => log(...a); return { log: l, info: l, warn: l, error: l, debug: l }; }", context)(log);
  vm.runInContext(STACKS, context)(host);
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
    await new Promise((resolve) => setImmediate(resolve));
    if (thrown) result = "error\tUncaught\t" + describe(thrown.value);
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
