// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-library.js > tests/data/library.tsv
// Generates tests/data/library.tsv: programs using the standard library,
// run by Node.js as scripts. Columns: the program as a JSON string, then, as
// a JSON string, what `nav-js batch` prints for it: the lines logged with
// `console.log` (`log<TAB>line`) and the result.
const util = require("util");
const vm = require("vm");
const cases = [
  // Math.
  "Math.max(1, 5, 3) + Math.min(4, 2, 8)", "Math.max()", "Math.min()", "Math.max(1, NaN, 3)", "Math.max(-0, 0) === 0 && 1 / Math.max(-0, 0)",
  "1 / Math.min(0, -0)", "Math.max('7', [8])", "Math.abs(-3.5) + Math.ceil(1.2) + Math.floor(-1.2) + Math.trunc(-1.7)",
  "Math.round(2.5) + '|' + Math.round(-2.5) + '|' + Math.round(0.49999999999999994) + '|' + 1 / Math.round(-0.4)",
  "Math.round(1e300) === 1e300", "Math.sign(-3) + Math.sign(4) + Math.sign(0)", "1 / Math.sign(-0)", "Math.sqrt(16) + Math.cbrt(27)",
  "Math.pow(2, 10) + Math.pow(4, 0.5)", "Math.pow(1, Infinity)", "Math.pow(NaN, 0)", "Math.pow(-8, 1 / 3)", "Math.hypot(3, 4)", "Math.hypot()",
  "Math.hypot(NaN, Infinity)", "Math.hypot(1, 1, 1, 1)", "Math.fround(5.5) + Math.fround(5.05)", "Math.PI + Math.E", "Math.SQRT2 * Math.SQRT1_2",
  "Math.atan2(1, 1) * 4", "Math.atan2(0, -0)", "Math.log2(8) + Math.log10(1000)", "Math.exp(0) + Math.log(1)", "typeof Math.random()",
  "let r = Math.random(); r >= 0 && r < 1", "Math.floor.name + Math.max.length + Math.hypot.length", "typeof Math", "Math + ''", "Object.keys(Math).length",
  "JSON.stringify(Math)", "Math.max = (a) => 'mine'; Math.max(1) + Math.min(1, 2)", "Math.min.call(null, 3, 1)", "Math.max.apply(null, [3, 9, 1])",
  // Strings.
  "'Hello'.toUpperCase() + 'WORLD'.toLowerCase()", "'abc'.charAt(1) + 'abc'.charAt(5) + 'abc'.charAt(-1)", "'abc'.charCodeAt(0) + 'abc'.charCodeAt(9)",
  "'😀'.codePointAt(0) + '|' + 'a😀'.codePointAt(1)", "'abc'.at(-1) + 'abc'.at(0) + 'abc'.at(5)", "'a-b-c'.split('-').length + 'a-b-c'.split('-', 2).join()",
  "'abc'.split('').join('|')", "''.split(',').length + ''.split('').length", "'a,b,'.split(',').length", "'abc'.split().length", "'abc'.split(undefined, 0).length",
  "'hello world'.indexOf('o') + 'hello world'.lastIndexOf('o') + 'hello'.indexOf('z')", "'hello'.indexOf('', 3) + 'hello'.indexOf('', 10)",
  "'aaa'.lastIndexOf('a', 1) + 'aaa'.lastIndexOf('a', -5)", "'hello'.includes('ell') + 'hello'.includes('ell', 2)",
  "'hello'.startsWith('he') + 'hello'.startsWith('l', 2) + 'hello'.endsWith('lo') + 'hello'.endsWith('l', 4)",
  "'hello'.slice(1, 3) + '|' + 'hello'.slice(-3) + '|' + 'hello'.slice(3, 1)", "'hello'.substring(3, 1) + '|' + 'hello'.substring(-2, 2)",
  "'hello'.substr(1, 3) + '|' + 'hello'.substr(-3, 2)", "'  hi  '.trim() + '|' + '  hi  '.trimStart() + '|' + '  hi  '.trimEnd() + '|'",
  "'\\u00a0\\ufeffx\\n'.trim().length", "'5'.padStart(3, '0') + '5'.padEnd(3, 'ab') + 'abc'.padStart(2) + 'x'.padStart(4)",
  "'ab'.repeat(3) + 'x'.repeat(0)", "'abc'.repeat(-1)", "'abc'.repeat(Infinity)", "'a-b-c'.replace('-', '+') + 'a-b-c'.replaceAll('-', '+')",
  "'abc'.replace('b', '[$&]') + 'abc'.replace('b', '$`') + 'abc'.replace('b', \"$'\") + 'abc'.replace('b', '$$') + 'abc'.replace('b', '$1')",
  "'abc'.replace('', '_') + '|' + 'abc'.replaceAll('', '_')", "'a.b.c'.replace('.', (m, i) => '[' + m + i + ']')",
  "'aXbXc'.replaceAll('X', (m, i, s) => i + s.length)", "'abc'.concat(1, [2, 3], null)", "'ß'.toUpperCase() + 'İ'.toLowerCase().length",
  "'ΑΣ'.toLowerCase()", "String.fromCharCode(72, 105, 65536 + 33)", "String(123) + String(null) + String([1, [2]]) + String(() => 0)", "String()",
  "'abc'.toString() + 'abc'.valueOf()", "'x'.hasOwnProperty('length') + 'x'.hasOwnProperty(0) + 'x'.hasOwnProperty(1)",
  "'abc'.slice.call(12345, 1, 3)", "let s = 'abc'; s.length + s[1]", "'abc'.at.name + 'abc'.slice.length",
  // Arrays.
  "[1, 2, 3].map((x) => x * 2).join()", "[1, 2, 3].map((x, i, a) => x + i + a.length).join()", "[1, 2, 3, 4].filter((x) => x % 2).join()",
  "[1, 2, 3].reduce((a, b) => a + b)", "[1, 2, 3].reduce((a, b) => a + b, 10)", "[[1], [2]].reduce((a, b) => a.concat(b), []).join()",
  "['a', 'b', 'c'].reduceRight((a, b) => a + b)", "[].reduce((a, b) => a)", "[1, 2, 3].reduce((a, b, i, arr) => a + i * arr.length, 0)",
  "let s = 0; [1, 2, 3].forEach((x) => { s += x; }); s", "let s = ''; [1, 2, 3].forEach(function (x) { s += this.p + x; }, {p: '-'}); s",
  "[1, 2, 3].some((x) => x > 2) + '|' + [1, 2, 3].every((x) => x > 0) + '|' + [].some((x) => true) + '|' + [].every((x) => false)",
  "[5, 12, 8].find((x) => x > 6) + '|' + [5, 12, 8].findIndex((x) => x > 6) + '|' + [5, 12, 8].findLast((x) => x > 6) + '|' + [5, 12, 8].findLastIndex((x) => x > 100)",
  "[1, 2, 3].find((x) => x > 5)", "[1, 2, 3].indexOf(2) + [1, 2, 3].indexOf(4) + [1, 2, 1].lastIndexOf(1) + [1, 2, 1].indexOf(1, 1)",
  "[NaN].indexOf(NaN) + '|' + [NaN].includes(NaN) + '|' + [1, 2].includes(2, -1) + '|' + [0].includes(-0)",
  "let a = [1, 2]; a.push(3, 4) + '|' + a.join()", "let a = [1, 2]; a.pop() + '|' + a.join() + '|' + [].pop()", "let a = [1, 2]; a.shift() + '|' + a.join()",
  "let a = [1, 2]; a.unshift(-1, 0) + '|' + a.join()", "let a = [1, 2, 3, 4, 5]; a.splice(1, 2).join() + '|' + a.join()",
  "let a = [1, 2, 3]; a.splice(1, 0, 'x', 'y').length + '|' + a.join()", "let a = [1, 2, 3]; a.splice(-1).join() + '|' + a.join()", "let a = [1, 2, 3]; a.splice().length + '|' + a.join()",
  "[1, 2, 3, 4].slice(1, 3).join() + '|' + [1, 2, 3].slice(-2).join() + '|' + [1, 2, 3].slice().join()", "[1, 2].concat([3, [4]], 5).length",
  "[1, [2, 3]].join('-') + '|' + [null, undefined, 1].join() + '|' + [].join() + '|' + [1, 2].join(undefined)", "[1, 2, 3].reverse().join()",
  "let a = [1, 2, 3]; a.reverse() === a", "['b', 'a', 'c'].sort().join()", "[10, 9, 1, 100].sort().join()", "[10, 9, 1, 100].sort((a, b) => a - b).join()",
  "[3, undefined, 1].sort().length + '|' + [3, undefined, 1].sort()[2]", "[{n: 2, k: 'a'}, {n: 1, k: 'b'}, {n: 2, k: 'c'}].sort((x, y) => x.n - y.n).map((x) => x.k).join()",
  "[1, 2, 3].sort(() => 0).join()", "[1, 2, 3].sort(5)", "[3, 2, 1].toSorted().join() + '|' + [1, 2].toReversed().join()",
  "let a = [3, 1, 2]; let b = a.toSorted(); a.join() + '|' + b.join()", "[1, 2, 3].with(1, 'x').join()", "[1, 2, 3].with(-1, 'x').join()",
  "[1, 2, 3, 4].toSpliced(1, 2, 'z').join()", "[1, 2, 3].fill(0).join() + '|' + [1, 2, 3, 4].fill(9, 1, 3).join()",
  "[1, [2, [3, [4]]]].flat().length + '|' + [1, [2, [3, [4]]]].flat(Infinity).join()", "[1, 2].flatMap((x) => [x, x * 10]).join()",
  "[1, 2, 3].at(-1) + [1, 2, 3].at(5)", "[1, 2, 3].toString() + '|' + String([1, 2])", "Array.isArray([]) + '|' + Array.isArray({})",
  "Array.of(7, 8).join() + '|' + Array.of().length", "Array.from([1, 2], (x) => x * 3).join()", "Array.from('héllo😀').length", "Array.from({length: 3, 0: 'a'}).join()",
  "Array.from({length: 2}, (v, i) => i * i).join()", "Array(3).length + '|' + Array(1, 2).join() + '|' + Array().length", "Array(-1)", "Array(1.5)",
  "[1].map(5)", "[1].map('a')", "[1].map({})", "[1].map(null)", "[1].map()", "[1].forEach(true)", "[1, 2, 3].map(parseInt).join()",
  "let a = [1, 2, 3]; a.forEach((x, i) => { if (i === 0) a.push(9); }); a.join()", "let a = [1, 2, 3]; let n = 0; a.forEach(() => { n++; a.pop(); }); n",
  "let a = [3, 1, 2]; a.sort() === a", "[].concat.length + [].push.name", "let a = [1]; a.push.call(a, 2) + a.length",
  // Objects.
  "Object.keys({b: 1, 1: 2, a: 3, 0: 4}).join()", "Object.values({x: 1, y: [2]}).length", "Object.entries({x: 1, y: 2}).join('|')", "Object.keys([5, 6]).join()",
  "Object.keys('ab').join()", "Object.keys(5).length", "Object.keys(null)", "Object.keys(undefined)", "let t = {a: 1}; Object.assign(t, {b: 2}, null, {a: 3}) === t && JSON.stringify(t)",
  "Object.assign(null)", "JSON.stringify(Object.assign({}, 'ab'))", "JSON.stringify(Object.fromEntries([['a', 1], ['b', [2]]]))", "Object.fromEntries([1])",
  "({a: 1}).hasOwnProperty('a') + '|' + ({a: 1}).hasOwnProperty('b') + '|' + [1].hasOwnProperty(0) + '|' + [1].hasOwnProperty('length')",
  "({}).toString() + [].toString() + Object.prototype.toString.call([]) + Object.prototype.toString.call(null) + Object.prototype.toString.call(Math)",
  "Object.prototype.hasOwnProperty.call({a: 1}, 'a') + '|' + Array.prototype.map.call([1, 2], (x) => x * 2).join() + '|' + Array.prototype.slice.call([1, 2, 3], 1).join()",
  "String.prototype.toUpperCase.call('abc') + Function.prototype.call.call((x) => x, null, 7) + typeof Array.prototype + Object.keys(Array.prototype).length",
  "Number.prototype.toFixed.call(1.25, 1) + Boolean.prototype.toString.call(true)", "let o = {a: 1}; o.valueOf() === o",
  "let f = () => 1; f.hasOwnProperty('name') + '|' + f.hasOwnProperty('x')", "JSON.stringify(Object())", "Object(null) !== null",
  "Object.keys({}).length + Object.keys([]).length", "let o = {}; o[2] = 'b'; o[1] = 'a'; o.z = 'z'; Object.keys(o).join()",
  // Numbers.
  "(1.005).toFixed(2) + '|' + (2.5).toFixed(0) + '|' + (-2.5).toFixed(0) + '|' + (1e21).toFixed(2) + '|' + (0.000001).toFixed(7)",
  "(123.456).toFixed(1) + '|' + (0).toFixed(2) + '|' + (-0.0001).toFixed(2) + '|' + (1.45).toFixed(1) + '|' + (8.345).toFixed(2)", "(1).toFixed(101)",
  "(255).toString(16) + '|' + (255).toString(2) + '|' + (-255).toString(36) + '|' + (0.5).toString(2) + '|' + (3.75).toString(16)",
  "(0.1).toString(3) + '|' + (1e21).toString(36) + '|' + (Math.PI).toString(7)", "(255).toString(1)", "(12).toString() + (12).toString(10)",
  "parseInt('0x1F') + '|' + parseInt('  12px') + '|' + parseInt('z', 36) + '|' + parseInt('1e3') + '|' + parseInt('') + '|' + parseInt('-0')",
  "parseInt('123', 0) + '|' + parseInt('11', 2) + '|' + parseInt('11', 1) + '|' + parseInt('11', 37) + '|' + parseInt('0x10', 16) + '|' + parseInt('0x10', 10)",
  "parseInt('zzzzzzzzzzzzzz', 36) + '|' + parseInt('123456789012345678901234567890')", "parseInt(0.0000005) + '|' + parseInt(null, 36)",
  "parseFloat('1e3x') + '|' + parseFloat('.5') + '|' + parseFloat('-.5e-3abc') + '|' + parseFloat('Infinityx') + '|' + parseFloat('x') + '|' + parseFloat('1.e2')",
  "Number('') + '|' + Number(' 12 ') + '|' + Number('12px') + '|' + Number(null) + '|' + Number([5]) + '|' + Number(undefined) + '|' + Number()",
  "Number.isInteger(5) + '|' + Number.isInteger(5.5) + '|' + Number.isInteger('5') + '|' + Number.isSafeInteger(Math.pow(2, 53))", "Number.isNaN('x') + '|' + isNaN('x') + '|' + Number.isFinite('1') + '|' + isFinite('1')",
  "Number.MAX_SAFE_INTEGER + '|' + Number.EPSILON + '|' + Number.MIN_VALUE + '|' + Number.MAX_VALUE", "Number.parseFloat === parseFloat", "Number.parseInt === parseInt",
  "Boolean('') + '|' + Boolean([]) + '|' + Boolean(0) + '|' + Boolean('0')", "true.toString() + false.valueOf()", "(5).valueOf() + (5).toFixed()",
  // JSON.
  "JSON.stringify({a: 1, b: [1, 'x', null], c: {d: true}})", "JSON.stringify([undefined, () => 1, NaN, Infinity, -0])", "JSON.stringify({a: undefined, b: () => 1})",
  "JSON.stringify(undefined) === undefined", "JSON.stringify('he said \"hi\"\\n\\ttab\\u0001')", "JSON.stringify({b: 1, 1: 2, a: 3})",
  "JSON.stringify({a: [1, {b: 2}]}, null, 2)", "JSON.stringify([1, [2, []], {}], null, '--')", "JSON.stringify({a: 1}, null, 20)",
  "JSON.stringify({a: 1, b: 2, c: 3}, ['c', 'a'])", "JSON.stringify({a: 1, b: 'x'}, (k, v) => typeof v === 'number' ? v * 10 : v)",
  "JSON.stringify({a: 5, toJSON() { return 'custom'; }})", "JSON.stringify({d: {toJSON(key) { return key + '!'; }}})", "JSON.stringify(null) + JSON.stringify(true) + JSON.stringify(3)",
  "let o = {}; o.self = o; JSON.stringify(o)", "let o = {a: {}}; o.a.b = o; JSON.stringify(o)", "let a = []; a[0] = a; JSON.stringify(a)",
  "let o = {x: {y: {}}}; o.x.y.z = o.x; JSON.stringify(o)", "let o = {a: {b: {c: {d: {}}}}}; o.a.b.c.d.e = o; JSON.stringify(o)",
  "let o = {a: {b: {c: {}}}}; o.a.b.c.d = o.a; JSON.stringify(o)", "let o = {a: [{}]}; o.a[0].x = o; JSON.stringify(o)",
  "JSON.parse('{\"x\": [1, 2, {\"y\": \"z\"}]}').x[2].y", "JSON.parse(' [1, \"a\", true, null, -1.5e2] ').join()", "JSON.parse('\"\\\\u0041\\\\n\"')",
  "JSON.parse('{\"b\": 1, \"1\": 2, \"a\": 3}') && Object.keys(JSON.parse('{\"b\": 1, \"1\": 2, \"a\": 3}')).join()", "JSON.parse('{\"a\": 1, \"a\": 2}').a",
  "JSON.parse('[1, 2, 3]', (k, v) => typeof v === 'number' ? v * 2 : v).join()", "JSON.stringify(JSON.parse('{\"a\": 1, \"b\": 2}', (k, v) => k === 'a' ? undefined : v))",
  "JSON.parse('x')", "JSON.parse('')", "JSON.parse('{')", "JSON.parse('[1,]')", "JSON.parse('{\"a\":}')", "JSON.parse('{a:1}')", "JSON.parse('\"abc')",
  "JSON.parse('1 2')", "JSON.parse('tru')", "JSON.parse('[1,2')", "JSON.parse('01')", "JSON.parse('-')", "JSON.parse('\"\\\\x\"')", "JSON.parse('\"a\\nb\"')",
  "JSON.parse('{\"a\":1,}')", "JSON.parse('{\"a\" 1}')", "JSON.parse('{\"a\":1 \"b\":2}')", "JSON.parse('1.')", "JSON.parse('1e')", "JSON.parse('\"\\\\u12\"')",
  "JSON.parse('[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, x]')", "JSON.parse('[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, x]')",
  "JSON.parse('[x, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]')", "JSON.parse('{\\n  \"a\": 1,\\n  \"b\": x\\n}')", "JSON.parse(5) + JSON.parse(true) + JSON.parse(null)",
  "JSON.stringify.length + JSON.parse.length + JSON.stringify.name", "typeof JSON + JSON",
  // console.log.
  "console.log('hi', 1, -0, [1, 2], {a: 'b'}, null, undefined, true); 5", "console.log({a: 1, b: {c: {d: {e: 1}}}})", "console.log([[1, [2, [3, [4]]]]])",
  "console.log('%s is %d years', 'Bob', 42, 'extra')", "console.log('%i|%f|%%|%c|%o', 42.9, '1.5', 'css', [1])", "console.log('a%', 1)", "console.log()",
  "console.log(\"it's\", [\"it's\", 'say \"hi\"', 'both \\' and \"'])", "console.log({'a-b': 1, 2: 'two', _ok: 3, $x: 4})", "console.log(() => 1, function named() {}, Math.max)",
  "let f = () => 1; f.x = 2; console.log(f)", "let o = {a: 1}; o.self = o; console.log(o)", "let a = [1]; a.push(a); console.log(a)",
  "console.log([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27])",
  "console.log(['apple', 'banana', 'cherry', 'date', 'elderberry', 'fig', 'grape', 'honeydew'])",
  "console.log({alpha: 'aaaaaaaaaaaa', beta: 'bbbbbbbbbbbbbbb', gamma: 'cccccccccccccccc', delta: 'dddddddddddddddd'})",
  "console.log([{a: 1, b: 2}, {a: 3, b: 4}])", "console.log({list: [1, 2, 3], nested: {deep: {deeper: {deepest: 1}}}})", "let a = []; for (let i = 0; i < 120; i++) a.push(i); console.log(a)",
  "console.log('line1\\nline2')", "console.log(['line1\\nline2'])", "console.info('i'); console.warn('w'); console.error('e')", "console.log(console.log.name, typeof console)",
  "console.log(1.5, 1e21, 1e-7, NaN, -Infinity)", "console.log({a: [], b: {}, c: ''})", "console.log([undefined, null])",
];
const render = v => Array.isArray(v) ? "[" + v.map(renderValue).join(", ") + "]"
  : "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
const renderFunction = f => f.name ? `[Function: ${f.name}]` : "[Function (anonymous)]";
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : typeof x === "function" ? renderFunction(x) : (x !== null && typeof x === "object" ? render(x) : String(x));
const show = v => typeof v === "string" ? JSON.stringify(v) : typeof v === "function" ? renderFunction(v) : (v !== null && typeof v === "object" ? render(v) : String(v));
const lines = [];
for (const source of cases) {
  // Each program runs in a fresh realm, so that one cannot change the
  // built-ins of the next.
  const logged = [];
  const log = (...args) => { logged.push("log\t" + util.format(...args)); };
  const sandbox = { console: { log, info: log, warn: log, error: log } };
  let result;
  try { result = "ok\t" + show(new vm.Script(source).runInNewContext(sandbox)); } catch (e) { result = "error\tUncaught\t" + e.constructor.name + ": " + e.message; }
  lines.push(JSON.stringify(source) + "\t" + JSON.stringify([...logged, result].join("\n")));
}
process.stdout.write(lines.join("\n") + "\n");
