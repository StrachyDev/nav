// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-collections.js > tests/data/collections.tsv
// Generates tests/data/collections.tsv: `Map` and `Set`, their methods,
// `forEach` while the collection changes, `Map.groupBy`, the set methods,
// conversions, errors and `console.log`, run by Node.js in a fresh realm
// each. Columns and the normalisation of logged stacks as in
// tests/data/gen-exceptions.js.
const util = require("util");
const vm = require("vm");

const cases = [
  // Construction.
  "new Map().size", "new Set().size", "new Map(undefined).size", "new Map(null).size", "new Set(null).size", "new Set(undefined).size",
  "new Map([[1, 'a'], [2, 'b']]).size", "new Map([[1, 'a'], [1, 'b']]).get(1)", "new Set([1, 2, 2, 3, 1]).size", "new Set('hello').size",
  "let s = new Set('héllo😀'); let r = []; s.forEach((v) => r.push(v)); r.join('|')", "new Set('').size", "new Map([]).size",
  "new Map([[1, 2], {}]).has(undefined)", "new Map([[1, 2], [3]]).get(3)", "new Map([['k']]).has('k')", "new Map([[1, 2, 3]]).get(1)",
  "let m = new Map([[1, 'a']]); let n = new Map(m); n.set(2, 'b'); m.size + ',' + n.size + ',' + n.get(1)",
  "let s = new Set([1, 2]); let t = new Set(s); t.add(3); s.size + ',' + t.size", "let m = new Map([[1, 'a'], [2, 'b']]); let s = new Set(m); s.size + ',' + s.has(m)",
  "let m = new Map([[1, 'a']]); let r = []; new Set(m).forEach((v) => r.push(Array.isArray(v) ? v.join(':') : v)); r.join()",
  "new Map(new Set([[1, 2], [3, 4]])).get(3)", "new Map(new Set([1]))",
  "let calls = []; let e = {get 0() { calls.push('k'); return 'key'; }, get 1() { calls.push('v'); return 'val'; }}; let m = new Map([e]); calls.join() + m.get('key')",
  "let a = [[1, 1]]; let e = {get 0() { a.push([2, 2]); return 0; }, 1: 0}; a.push(e); let m = new Map(a); m.size + ':' + a.length",
  "let e = {get 0() { throw new Error('getter'); }}; let r; try { new Map([e]); } catch (err) { r = err.message; } r",
  "Map()", "Set()", "Map.call({})", "Map.apply(null, [])", "Map.bind(null)()", "new (Map.bind(null))([[1, 2]]).get(1)", "new (Set.bind(null, [7]))().has(7)",
  "new Map(1)", "new Map(1.5)", "new Set(-0)", "new Set(NaN)", "new Map(true)", "new Set(false)", "new Map({})", "new Set({length: 2, 0: 'a'})", "new Map(() => 1)",
  "new Set(function f() {})", "new Map([1])", "new Map(['ab'])", "new Map([null])", "new Map([undefined])", "new Map([[1, 2], 'xy'])", "new Map([[1, 2], 3])", "new Map('ab')",
  "new Map([true])", "let o = {}; new Map(o)", "let n = 5; new Set(n)", "new Map(Math)", "new Set(new Error('x'))", "new Set(Map.prototype)", "new Map(Set.prototype)", "new Set(Function.prototype)", "new Set(Number.prototype)", "new Map(Object.create({}))", "Map.groupBy(Function.prototype, (x) => x)",
  "typeof Map", "typeof Set", "typeof new Map()", "Map.name", "Set.name", "Map.length", "Set.length", "Map.prototype.constructor === Map", "Set.prototype.constructor === Set",
  "new Map() instanceof Map", "new Set() instanceof Set", "new Map() instanceof Set", "new Map() instanceof Object", "Object.getPrototypeOf(new Map()) === Map.prototype",
  "Object.getPrototypeOf(Map.prototype) === Object.prototype", "Object.getPrototypeOf(Map) === Function.prototype", "new Map().constructor === Map", "new Set().constructor.name",
  "new Map() === new Map()", "let m = new Map(); m === m", "new Map() == new Map()",
  // get, set, has, delete, clear.
  "let m = new Map(); m.set('a', 1).set('b', 2) === m", "let s = new Set(); s.add(1).add(2) === s", "let m = new Map(); m.set(1, 'x'); m.get(1)", "new Map().get('missing')",
  "let m = new Map(); m.set(NaN, 'nan'); m.get(NaN)", "let m = new Map(); m.set(-0, 'zero'); m.get(0) + m.get(-0)", "let m = new Map(); m.set(0, 'z'); m.has(-0)",
  "let s = new Set([NaN]); s.has(NaN) + ',' + s.has(0 / 0)", "let s = new Set([-0]); let r; s.forEach((v) => { r = 1 / v; }); r", "let m = new Map([[-0, 1]]); let r; m.forEach((v, k) => { r = 1 / k; }); r",
  "let m = new Map(); m.set(1, -0); 1 / m.get(1)", "let m = new Map(); m.set(1, 'n').set('1', 's'); m.get(1) + m.get('1') + m.size", "let m = new Map(); m.set(true, 'b').set('true', 's'); m.get(true) + m.get('true')",
  "let m = new Map(); m.set(null, 'n').set(undefined, 'u'); m.get(null) + m.get(undefined) + m.size", "let m = new Map(); m.set(undefined, 1); m.has(undefined) + ',' + m.has(null) + ',' + m.has()",
  "let m = new Map(); m.set(); m.size + ',' + m.has(undefined) + ',' + m.get(undefined)", "let s = new Set(); s.add(); s.has(undefined)",
  "let a = {}; let b = {}; let m = new Map([[a, 'a'], [b, 'b']]); m.get(a) + m.get(b) + m.get({})", "let f = () => 1; let m = new Map([[f, 'fn']]); m.get(f) + m.has(() => 1)",
  "let a = [1]; let s = new Set([a, [1]]); s.size + ',' + s.has(a) + ',' + s.has([1])", "let m = new Map(); m.set('a', 1); m.set('a', 2); m.get('a') + ',' + m.size",
  "let m = new Map([['a', 1], ['b', 2], ['c', 3]]); m.set('a', 9); let r = []; m.forEach((v, k) => r.push(k + v)); r.join()",
  "let m = new Map([['a', 1], ['b', 2], ['c', 3]]); m.delete('a'); m.set('a', 9); let r = []; m.forEach((v, k) => r.push(k + v)); r.join()",
  "let m = new Map([[1, 1]]); m.delete(1) + ',' + m.delete(1) + ',' + m.size", "new Set().delete(1)", "let s = new Set([1, 2]); s.clear() === undefined && s.size === 0",
  "let m = new Map([[1, 1]]); let r = m.clear(); typeof r + m.size", "let m = new Map([[1, 1]]); m.clear(); m.set(2, 2); m.get(2) + ',' + m.has(1)",
  "let m = new Map([[1, 'a']]); m.delete(-0); m.delete(1); m.size", "let s = new Set(['x']); s.delete('x'); s.add('x'); s.has('x') + ',' + s.size",
  "let m = new Map(); for (let i = 0; i < 1000; i++) m.set(i, i * 2); let sum = 0; for (let i = 0; i < 1000; i++) sum += m.get(i); sum + ',' + m.size",
  "let m = new Map(); for (let i = 0; i < 1000; i++) m.set('k' + i, i); for (let i = 0; i < 1000; i += 2) m.delete('k' + i); let r = []; m.forEach((v) => { if (v < 12) r.push(v); }); r.join() + '|' + m.size",
  "let s = new Set(); for (let i = 0; i < 500; i++) { s.add(i); s.delete(i - 3); } let r = []; s.forEach((v) => r.push(v)); r.join()",
  "let s = new Set(); for (let i = 0; i < 300; i++) s.add(i % 7); s.size", "let m = new Map(); for (let i = 0; i < 100; i++) { m.set(i % 5, i); } let r = []; m.forEach((v, k) => r.push(k + ':' + v)); r.join()",
  "let m = new Map(); for (let i = 0; i < 64; i++) m.set(i, i); for (let i = 0; i < 60; i++) m.delete(i); for (let i = 0; i < 60; i++) m.set(i, -i); let r = []; m.forEach((v, k) => r.push(k)); r.slice(0, 8).join()",
  "let m = new Map([['x', 1]]); m.x = 5; m.x + ',' + m.get('x') + ',' + m.size", "let m = new Map(); m.size = 10; m.size", "'use strict'; new Map().size = 1",
  "let m = new Map(); m.get = () => 'own'; m.get(1)", "let s = new Set(); s.add = 5; let r; try { s.add(1); } catch (e) { r = String(e); } r",
  "let m = new Map([[1, 2]]); Object.keys(m).length + ',' + JSON.stringify(Object.entries(m))", "let m = new Map(); m.a = 1; Object.keys(m).join()",
  "new Map().hasOwnProperty('size')", "Map.prototype.hasOwnProperty('size')", "'size' in new Map()", "'get' in new Map()", "'add' in new Map()", "'keys' in new Set()", "'toString' in new Set()",
  "typeof Map.prototype.get", "typeof new Map().keys", "typeof new Set().union", "Map.prototype.set.length + ',' + Map.prototype.get.length + ',' + Map.prototype.forEach.length + ',' + Map.prototype.clear.length",
  "Set.prototype.add.name + ',' + Set.prototype.keys.name + ',' + Set.prototype.entries.name + ',' + Set.prototype.union.length", "Set.prototype.keys === Set.prototype.values", "Map.prototype.keys === Map.prototype.values",
  "Map.groupBy.length + Map.groupBy.name", "String(Map.prototype.get)", "'' + Set.prototype.add", "new Map().get.call(new Map([[1, 'b']]), 1)",
  "let m = new Map(); Object.defineProperty(m, 'x', {value: 1}); m.x", "'use strict'; let m = new Map(); Object.defineProperty(m, 'x', {value: 1}); m.x = 2",
  "'use strict'; let m = new Map(); Object.defineProperty(m, 'x', {value: 1}); delete m.x", "'use strict'; let m = new Map(); Object.defineProperty(m, 'x', {get() { return 1; }}); m.x = 2",
  // forEach.
  "let r = []; new Map([['a', 1], ['b', 2]]).forEach((v, k, m) => r.push(k + v + (m instanceof Map))); r.join()", "let r = []; new Set(['a', 'b']).forEach((v, k, s) => r.push(v + k + s.size)); r.join()",
  "new Map([[1, 1]]).forEach(() => 5)", "let r = []; let ctx = {tag: 'T'}; new Map([[1, 1]]).forEach(function () { r.push(this.tag); }, ctx); r.join()",
  "'use strict'; let r = []; new Set([1]).forEach(function () { r.push(this); }, 7); r[0]", "let r = []; new Set([1]).forEach(function () { 'use strict'; r.push(typeof this); }); r[0]",
  "new Map().forEach()", "new Map().forEach(1)", "new Map().forEach('s')", "new Map().forEach({})", "new Map().forEach(null)", "new Set().forEach()", "new Set([1]).forEach([])",
  "let m = new Map([[1, 1], [2, 2]]); let r = []; m.forEach((v, k) => { r.push(k); if (k === 1) m.set(3, 3); }); r.join()",
  "let m = new Map([[1, 1], [2, 2], [3, 3]]); let r = []; m.forEach((v, k) => { r.push(k); if (k === 1) m.delete(2); }); r.join()",
  "let m = new Map([[1, 1], [2, 2], [3, 3]]); let r = []; m.forEach((v, k) => { r.push(k); if (k === 2) m.delete(1); }); r.join() + '|' + m.size",
  "let m = new Map([[1, 1], [2, 2]]); let r = []; m.forEach((v, k) => { r.push(k); m.clear(); }); r.join() + '|' + m.size",
  "let m = new Map([[1, 1], [2, 2]]); let r = []; m.forEach((v, k) => { r.push(k); if (k === 1) { m.clear(); m.set(3, 3); } }); r.join()",
  "let m = new Map([[1, 1], [2, 2], [3, 3]]); let r = []; m.forEach((v, k) => { r.push(k); if (k === 1) { m.delete(2); m.set(2, 'x'); } }); r.join()",
  "let m = new Map([[1, 1]]); let r = []; m.forEach((v, k) => { r.push(k); if (r.length < 5) { m.delete(k); m.set(k, v); } }); r.join()",
  "let m = new Map([[1, 'a'], [2, 'b']]); let r = []; m.forEach((v, k) => { r.push(v); m.set(2, 'B'); }); r.join()",
  "let s = new Set([1, 2, 3]); let r = []; s.forEach((v) => { r.push(v); if (v < 6) s.add(v + 3); }); r.join()",
  "let s = new Set([1, 2, 3, 4]); let r = []; s.forEach((v) => { r.push(v); s.delete(v + 1); }); r.join()",
  "let m = new Map([[1, 1], [2, 2], [3, 3], [4, 4]]); let r = []; m.forEach((v, k) => { r.push(k); m.forEach((v2, k2) => { if (k2 === 2) m.delete(3); }); }); r.join()",
  "let m = new Map([[1, 1], [2, 2], [3, 3]]); let r = []; m.forEach((v, k) => { r.push('o' + k); m.forEach((v2, k2) => { r.push('i' + k2); if (k2 === 2) m.clear(); }); }); r.join()",
  "let m = new Map(); for (let i = 0; i < 40; i++) m.set(i, i); let r = []; m.forEach((v, k) => { if (k < 30) { for (let j = k + 1; j < 40; j++) m.delete(j); m.set(100 + k, 0); } r.push(k); }); r.join()",
  "let s = new Set(); for (let i = 0; i < 30; i++) s.add(i); let r = []; s.forEach((v) => { r.push(v); for (let j = 0; j < 30; j++) s.delete(j); if (v < 3) s.add(50 + v); }); r.join() + '|' + s.size",
  "let s = new Set([0]); let n = 0; s.forEach((v) => { n++; if (n < 200) { s.delete(v); s.add(v + 1); } }); n + ',' + s.size + ',' + s.has(199)",
  "let m = new Map([[1, 1], [2, 2]]); let r = []; try { m.forEach((v, k) => { r.push(k); throw 'stop'; }); } catch (e) { r.push(e); } m.set(3, 3); m.forEach((v, k) => r.push(k)); r.join()",
  "let m = new Map(); for (let i = 0; i < 20; i++) m.set(i, i); let r = []; for (let t = 0; t < 30; t++) { try { m.forEach(() => { throw t; }); } catch (e) {} } m.forEach((v, k) => { if (k > 15) r.push(k); }); r.join()",
  "let m = new Map([[1, 1]]); m.forEach((v, k, map) => map.set(k, v + 1)); m.get(1)",
  "let r = []; new Map([[1, 'a']]).forEach(console.log); r.length", "new Set(['x', 'y']).forEach((v) => console.log(v))",
  // Map.groupBy.
  "let g = Map.groupBy([1, 2, 3, 4, 5], (x) => x % 2 ? 'odd' : 'even'); g.get('odd').join() + '|' + g.get('even').join() + '|' + g.size",
  "let g = Map.groupBy('abcab', (c) => c); g.get('a').length + ',' + g.size", "let g = Map.groupBy([1.5, -0, 0, NaN, NaN], (x) => x); g.size + ',' + g.get(0).length + ',' + g.get(NaN).length",
  "let g = Map.groupBy([1, 2, 3], (x, i) => i); g.get(0).length + ',' + g.get(2)[0]", "let k = {}; let g = Map.groupBy([1, 2], () => k); g.get(k).join()",
  "let g = Map.groupBy(new Set([1, 2, 3]), (x) => x > 1); g.get(true).join()", "let g = Map.groupBy(new Map([['a', 1], ['b', 2]]), (e) => e[1] % 2); g.get(1)[0].join(':')",
  "let a = [1, 2]; let g = Map.groupBy(a, (x) => { if (x < 4) a.push(x + 2); return 'all'; }); g.get('all').join()",
  "let a = [1, 2, 3, 4]; let g = Map.groupBy(a, (x) => { a.pop(); return x; }); g.size", "let s = new Set([1, 2]); let g = Map.groupBy(s, (x) => { if (x < 5) s.add(x + 2); return 0; }); g.get(0).join()",
  "Map.groupBy([], (x) => x).size", "let g = Map.groupBy([1, 2], (x) => -0); let r; g.forEach((v, k) => { r = 1 / k; }); r",
  "Map.groupBy()", "Map.groupBy(null, (x) => x)", "Map.groupBy(undefined)", "Map.groupBy(1)", "Map.groupBy([1])", "Map.groupBy([1], 1)", "Map.groupBy([1], 's')", "Map.groupBy([1], {})",
  "Map.groupBy([1], null)", "Map.groupBy([1], true)", "Map.groupBy({}, (x) => x)", "Map.groupBy(5, (x) => x)", "Map.groupBy(true, (x) => x)", "Map.groupBy(() => 1, (x) => x)",
  "let r; try { Map.groupBy([1, 2], (x) => { if (x === 2) throw 'cb'; return x; }); } catch (e) { r = e; } r", "Map.groupBy('😀a', (c) => c.length).get(2).join()",
  // Set methods.
  "let u = new Set([1, 2]).union(new Set([2, 3])); let r = []; u.forEach((v) => r.push(v)); r.join()", "let u = new Set([1, 2]).union(new Map([[3, 'x'], [1, 'y']])); let r = []; u.forEach((v) => r.push(v)); r.join()",
  "let a = new Set([1, 2]); let u = a.union(a); (u !== a) + ',' + u.size", "new Set().union(new Set()).size",
  "let r = []; new Set([1, 2, 3]).intersection(new Set([3, 2])).forEach((v) => r.push(v)); r.join()", "let r = []; new Set([3, 2]).intersection(new Set([1, 2, 3])).forEach((v) => r.push(v)); r.join()",
  "let r = []; new Set([1, 2, 3, 4]).intersection(new Map([[4, 0], [2, 0]])).forEach((v) => r.push(v)); r.join()", "let r = []; new Set([4, 2]).intersection(new Map([[1, 0], [2, 0], [4, 0]])).forEach((v) => r.push(v)); r.join()",
  "let r = []; new Set([1, 2, 3]).difference(new Set([2])).forEach((v) => r.push(v)); r.join()", "let r = []; new Set([1, 2]).difference(new Set([2, 3, 4])).forEach((v) => r.push(v)); r.join()",
  "let r = []; new Set([1, 2, 3]).difference(new Map([[1, 0]])).forEach((v) => r.push(v)); r.join()",
  "let r = []; new Set([1, 2, 3]).symmetricDifference(new Set([4, 3, 5])).forEach((v) => r.push(v)); r.join()", "let r = []; new Set([1]).symmetricDifference(new Map([[1, 0], [2, 0]])).forEach((v) => r.push(v)); r.join()",
  "new Set([1, 2]).isSubsetOf(new Set([1, 2, 3]))", "new Set([1, 4]).isSubsetOf(new Set([1, 2, 3]))", "new Set([1, 2, 3, 4]).isSubsetOf(new Set([1, 2, 3]))", "new Set().isSubsetOf(new Set())",
  "new Set([1, 2]).isSubsetOf(new Map([[1, 0], [2, 0]]))", "new Set([1, 2, 3]).isSupersetOf(new Set([1, 3]))", "new Set([1]).isSupersetOf(new Set([1, 3]))", "new Set([1, 2]).isSupersetOf(new Map([[2, 'x']]))",
  "new Set([1, 2]).isDisjointFrom(new Set([3]))", "new Set([1, 2]).isDisjointFrom(new Set([3, 4, 2]))", "new Set([1, 2, 5]).isDisjointFrom(new Set([5]))", "new Set([1]).isDisjointFrom(new Map([[2, 1]]))",
  "let s = new Set([NaN, 0]); s.intersection(new Set([NaN, -0])).size", "let r = []; new Set([1]).union(new Set([-0])).forEach((v) => r.push(1 / v)); r.join()",
  "new Set().union()", "new Set().union(1)", "new Set().union('abc')", "new Set().isSubsetOf(null)", "new Set().union({})", "new Set().union({size: 1})", "new Set().union({size: 1, has() {}})",
  "new Set().union([1])", "new Set().union({size: -1, has() {}, keys() {}})", "new Set().union({size: -Infinity, has() {}, keys() {}})", "new Set().difference({size: undefined})",
  "let r; try { new Set().union({get size() { throw 'gs'; }}); } catch (e) { r = e; } r", "new Set().union({size: {}})", "new Set().union({size: 1.5, has: 1, keys() {}})",
  "new Set().intersection({size: Infinity, has() {}, keys: 5})", "let o = new Set([2]); Object.defineProperty(o, 'size', {value: NaN}); let r; try { new Set([1]).union(o); } catch (e) { r = String(e); } r",
  "Set.prototype.union.call({}, new Set())", "Set.prototype.isSubsetOf.call(new Map(), new Set())",
  // Conversions.
  "String(new Map())", "String(new Set([1]))", "'' + new Map([[1, 2]])", "`${new Set()}`", "new Map() + 1", "Number(new Set())", "new Map() == '[object Map]'",
  "Object.prototype.toString.call(new Map())", "Object.prototype.toString.call(new Set())", "Object.prototype.toString.call(Map.prototype)", "Object.prototype.toString.call(Set.prototype)",
  "Object.prototype.toString.call(Map)", "String(Map.prototype)", "new Map().toString()", "JSON.stringify(new Map([[1, 2]]))", "JSON.stringify(new Set([1]))", "JSON.stringify({m: new Map(), s: new Set([1])})",
  "let m = new Map([[1, 2]]); m.extra = 'x'; JSON.stringify(m)", "JSON.stringify([new Map()])", "[new Map(), new Set()].join()", "new Map().valueOf() instanceof Map", "Object.keys(Map.prototype).length",
  // Receivers.
  "Map.prototype.get.call({}, 1)", "Map.prototype.get.call(1, 1)", "Map.prototype.get.call('s', 1)", "Map.prototype.get.call(undefined, 1)", "Map.prototype.get.call(null, 1)",
  "Map.prototype.get.call([1, 2], 1)", "Map.prototype.get.call(new Set(), 1)", "Map.prototype.get.call(() => 1, 1)", "Map.prototype.get.call(function f() {}, 1)",
  "Map.prototype.get.call(Object.create(null), 1)", "function Foo() {} Map.prototype.get.call(new Foo(), 1)", "Map.prototype.get.call(new Error('x'), 1)", "Map.prototype.get.call(Map.prototype, 1)",
  "Map.prototype.get.call(true, 1)", "Map.prototype.get.call(Math, 1)", "Map.prototype.get.call({constructor: 5}, 1)", "Map.prototype.get.call({toString() { return 'x'; }}, 1)",
  "Map.prototype.get.call(Array.prototype, 1)", "Map.prototype.get.call(Error.prototype, 1)", "Map.prototype.get.call(new TypeError('m'), 1)", "Map.prototype.get.call(-0, 1)", "Map.prototype.get.call(1e21, 1)",
  "Map.prototype.get.call(String.prototype, 1)", "Map.prototype.get.call(Function.prototype, 1)", "Map.prototype.get.call({constructor: (function f() {}).bind(null)}, 1)",
  "Map.prototype.set.call({}, 1)", "Map.prototype.has.call({}, 1)", "Map.prototype.delete.call({}, 1)", "Map.prototype.clear.call({})", "Map.prototype.forEach.call({}, (x) => x)",
  "Map.prototype.keys.call({})", "Map.prototype.entries.call({})", "Map.prototype.values.call(new Set())", "Set.prototype.add.call({}, 1)", "Set.prototype.has.call(new Map(), 1)",
  "Set.prototype.forEach.call({})", "Set.prototype.keys.call({})", "Set.prototype.values.call({})", "Set.prototype.entries.call(new Map())", "Map.prototype.size", "Set.prototype.size",
  "new Map.prototype.get()", "new Set.prototype.add(1)", "let m = new Map(); let get = m.get; get(1)", "let s = new Set(); let has = s.has; has.call(s, 1)",
  // console.log.
  "console.log(new Map([['a', 1], ['b', {x: 1}]]))", "console.log(new Set([1, 2, 3]))", "console.log(new Map())", "console.log(new Set())",
  "let m = new Map(); m.set('self', m); console.log(m)", "let s = new Set(); s.add(s); console.log(s)", "let m = new Map(); m.set(m, 1); console.log(m)",
  "console.log({a: {b: {c: new Map([[1, 2]])}}})", "console.log({a: {b: new Map([[1, {c: {d: 1}}]])}})", "console.log({a: {b: {c: new Set()}}})", "console.log({a: {b: {c: new Set([1])}}})",
  "console.log({a: {b: {c: new Map()}}})", "console.log([new Map([[1, 2]])])", "let m = new Map([[1, 2]]); m.x = 5; console.log(m)", "let m = new Map(); m.x = 5; console.log(m)",
  "let s = new Set([1]); s.y = {z: [1]}; console.log(s)", "let m = new Map(); Object.defineProperty(m, 'g', {get() { return 1; }, enumerable: true}); console.log(m)",
  "let m = new Map([[1, 1]]); Object.defineProperty(m, 'hidden', {value: 1}); console.log(m)",
  "console.log(new Map(Array.from({length: 30}, (_, i) => [i, 'value' + i])))", "console.log(new Set(Array.from({length: 105}, (_, i) => i)))", "console.log(new Map(Array.from({length: 101}, (_, i) => [i, i])))",
  "console.log(new Set([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30]))",
  "console.log(new Map([[{a: 1}, [1, 2]], [[3], new Set(['x'])]]))", "console.log(Map.prototype)", "console.log(Set.prototype)", "console.log(Map, Set)", "console.log(new Map([[Map, Set]]))",
  "console.log(new Map([[1, 'a'.repeat(70)]]))", "console.log(new Map([['aaaaaaaaaaaaaaaaaaaa', 'bbbbbbbbbbbbbbbbbbbbbbbbbb'], ['cccccccccccccccccc', 'ddddddddddd']]))",
  "console.log(new Set(['aaaaaaaaaaaaaaaaaaaa', 'bbbbbbbbbbbbbbbbbbbbbbbbbb', 'cccccccccccccccccc', 'ddddddddddd']))", "let c = {}; c.m = new Map([['c', c]]); console.log(c)",
  "console.log(new Map([[NaN, -0], [-0, 0]]))", "console.log(new Set([-0, NaN, undefined, null, true, 'x']))", "console.log('%O', new Map([[1, {a: {b: {c: {}}}}]]))",
  "console.log({x: new Map([[1, {a: {b: 1}}]])})", "console.log(new Map([[new Map([[1, new Map([[2, new Map([[3, 4]])]])]]), 1]]))",
  "console.log(new Map([[1, function f() {}], [() => 1, JSON.parse('{}')]]))", "console.log(new Map([['it\\'s', \"q\\\"\"], ['\\n', 1]]))", "console.log('m:', new Map([[1, 2]]), 's:', new Set([3]))",
  "console.log(new Map([[new Error('in key'), 1]]))", "console.log(new Set([new TypeError('t')]))", "console.log([new Set([1]), new Set([2])])", "console.log(new Map([[1, [new Map()]]]))",
  "let m = new Map(); m.constructor = Object; console.log(m)", "console.log(new Map([[1, new Set([new Map([[2, {deep: {deeper: 1}}]])])]]))",
  "let a = new Map(); let b = new Map([[a, 1]]); a.set(b, 2); console.log(a)", "let s = new Set([1]); let o = {s: s, t: s}; console.log(o)",
  "let m = new Map(); for (let i = 0; i < 10; i++) m.set('key' + i, i); console.log(m)", "let m = new Map(); for (let i = 0; i < 12; i++) m.set(i, i); m.delete(3); console.log(m)",
];
// Line breaking right around the break length, at the top and nested.
for (let n = 60; n <= 72; n++) cases.push(`console.log(new Map([['k', '${"x".repeat(n)}']]))`);
for (let n = 50; n <= 66; n += 2) cases.push(`console.log({key: new Set(['${"y".repeat(n)}'])})`);
for (let n = 64; n <= 72; n++) cases.push(`let m = new Map([['a', '${"z".repeat(n)}']]); m.set(m, 1); console.log(m)`);
for (let n = 30; n <= 40; n += 2) cases.push(`console.log(new Map([['${"p".repeat(n)}', 1], ['${"q".repeat(n)}', 2]]))`);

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
