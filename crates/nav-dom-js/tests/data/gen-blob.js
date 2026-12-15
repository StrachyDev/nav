// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/blob.tsv: `Blob` of strings and of other blobs,
// its constructor and options, `size`, `type`, `slice` and `text()`, run by
// a browser, Chromium, with the harness of tests/data/gen-dom.js: run this
// file's text in the console of a page served over HTTP, under Windows
// (the native line ending is the system's). What Nav refuses (parts that
// are buffers or typed arrays, which nav-js does not have; `arrayBuffer`,
// `bytes`, `stream`, `textStream`) is not here, and neither is when the
// promise of `text()` settles against timers, which depends on how long
// Chromium's reading takes: see tests/dom.rs and docs/compilation.md
// (M6an).
(async () => {
  // The probe of tests/data/gen-interfaces.js.
  const probe = "const flags = (d) => d === undefined ? 'none' : ('value' in d ? 'data' : 'accessor') + (d.writable ? ' w' : '') + (d.enumerable ? ' e' : '') + (d.configurable ? ' c' : '');"
    + "const thrown = (f) => { try { f(); return 'returned'; } catch (e) { return e.name + ': ' + e.message; } };"
    + "const probe = (n, constructs) => { const I = window[n]; const P = I.prototype; const parent = Object.getPrototypeOf(I) === Function.prototype ? '(Function.prototype)' : Object.getPrototypeOf(I).name;"
    + " const pp = Object.getPrototypeOf(P); const above = pp === Object.prototype ? '(Object.prototype)' : Object.prototype.toString.call(pp);"
    + " const statics = Object.getOwnPropertyNames(I).sort().map((k) => { const d = Object.getOwnPropertyDescriptor(I, k); return typeof d.value === 'number' ? k + '=' + d.value + ' ' + flags(d) : k; });"
    + " const constants = Object.getOwnPropertyNames(P).filter((k) => /^[A-Z][A-Z_0-9]+$/.test(k) && typeof Object.getOwnPropertyDescriptor(P, k).value === 'number').sort().map((k) => k + '=' + Object.getOwnPropertyDescriptor(P, k).value + ' ' + flags(Object.getOwnPropertyDescriptor(P, k)));"
    + " return [n, typeof I, I.name, I.length, flags(Object.getOwnPropertyDescriptor(window, n)), flags(Object.getOwnPropertyDescriptor(I, 'prototype')), flags(Object.getOwnPropertyDescriptor(P, 'constructor')), P.constructor === I, flags(Object.getOwnPropertyDescriptor(P, Symbol.toStringTag)), P[Symbol.toStringTag], parent, above, Object.prototype.toString.call(P), Object.getOwnPropertySymbols(I).length, Function.prototype.toString.call(I), thrown(() => I()), constructs ? '(constructs)' : thrown(() => new I()), statics.join(','), constants.join(','), Object.getOwnPropertyNames(P).sort().join(',')].join(' | '); };";
  const flags = "const flags = (d) => d === undefined ? 'none' : ('value' in d ? 'data ' + typeof d.value + (typeof d.value === 'function' ? ' ' + d.value.name + ' ' + d.value.length : '') : 'accessor' + (d.get ? ' get ' + d.get.name + ' ' + d.get.length : '') + (d.set ? ' set ' + d.set.name + ' ' + d.set.length : '')) + (d.writable ? ' w' : '') + (d.enumerable ? ' e' : '') + (d.configurable ? ' c' : '');";
  const show = "const show = (f) => { try { const b = f(); return b instanceof Blob ? 'size ' + b.size + ' type ' + JSON.stringify(b.type) : String(b); } catch (e) { return e.name + ': ' + e.message; } };";
  // Logs the text of each blob, in order, once all are read.
  const texts = "const texts = (blobs) => Promise.all(blobs.map((b) => b.text())).then((all) => console.log(JSON.stringify(all)));";
  const cases = [
    ["", [probe + "console.log(probe('Blob', true))"], 0],
    ["", [flags + "for (const k of ['size', 'type', 'slice', 'text', 'arrayBuffer', 'bytes', 'stream', 'textStream']) console.log(k, flags(Object.getOwnPropertyDescriptor(Blob.prototype, k))); const b = new Blob(['x']); console.log(Object.prototype.toString.call(b), String(b), Object.getOwnPropertyNames(b).length, b instanceof Blob, Object.getPrototypeOf(b) === Blob.prototype, b === new Blob(['x']), b.constructor === Blob)"], 0],
    // Parts: strings and blobs.
    ["<p id=p>x</p>", [show + "for (const f of [() => new Blob(), () => new Blob([]), () => new Blob(undefined), () => new Blob(null), () => new Blob('abc'), () => new Blob(5), () => new Blob(true), () => new Blob(Symbol('s')), () => new Blob({}), () => new Blob({length: 1, 0: 'a'}), () => new Blob(['abc']), () => new Blob(['é€😀']), () => new Blob(['a', 'bc', 1, null, undefined, true, {}, [1, 2], -0, 1e21]), () => new Blob([Symbol('s')]), () => new Blob(['x', {toString() { return 'yz'; }}]), () => new Blob([document.getElementById('p')]), () => new Blob(new Set(['ab', 'c'])), () => new Blob(new Map([['k', 'v']])), () => new Blob([new Blob(['ab']), 'c', new Blob([])]), () => Blob(['x'])]) console.log(show(f))"], 0],
    ["", [texts + "texts([new Blob(['a', 'bc', 1, null, undefined, true, {}, [1, 2]]), new Blob(['é€😀']), new Blob([new Blob(['ab']), 'c']), new Blob(new Map([['k', 'v']])), new Blob(), new Blob(['\\uFEFFabc']), new Blob(['\\uFEFF\\uFEFFx'])])"], 0],
    // Options: `endings`, then `type`.
    ["", [show + "for (const f of [() => new Blob(['x'], {type: 'Text/HTML'}), () => new Blob(['x'], {type: 'text/plain; charset=UTF-8'}), () => new Blob(['x'], {type: 'a\\u00e9'}), () => new Blob(['x'], {type: 'a\\u007f'}), () => new Blob(['x'], {type: 'a\\tb'}), () => new Blob(['x'], {type: ' a~ '}), () => new Blob(['x'], {type: 5}), () => new Blob(['x'], {type: null}), () => new Blob(['x'], {type: undefined}), () => new Blob(['x'], {type: Symbol('s')}), () => new Blob(['x'], {endings: 'native'}), () => new Blob(['a\\nb'], {endings: 'native'}), () => new Blob(['a\\r\\nb\\rc\\n\\r'], {endings: 'native'}), () => new Blob(['a\\nb'], {endings: 'transparent'}), () => new Blob(['a\\nb'], {endings: undefined}), () => new Blob(['x'], {endings: 'bad'}), () => new Blob(['x'], {endings: 'NATIVE'}), () => new Blob(['x'], {endings: null}), () => new Blob(['x'], 5), () => new Blob(['x'], 'str'), () => new Blob(['x'], null), () => new Blob(['x'], () => 0), () => new Blob(['x'], [1])]) console.log(show(f))"], 0],
    ["", [texts + "texts([new Blob(['a\\nb'], {endings: 'native'}), new Blob(['a\\r\\nb\\rc\\n\\r'], {endings: 'native'}), new Blob([new Blob(['x\\n'], {endings: 'native'}), '\\n'], {endings: 'native'}), new Blob([new Blob(['x\\n']), '\\r'], {endings: 'native'}), new Blob(['a\\nb'], {endings: 'transparent'})])"], 0],
    ["", ["const log = []; try { new Blob([{toString() { log.push('part'); return 'p'; }}], {get type() { log.push('type'); return 't'; }, get endings() { log.push('endings'); return 'native'; }}); } catch (e) { log.push(e.message); } try { new Blob([{toString() { throw new Error('part first'); }}], {get type() { log.push('late'); return ''; }}); } catch (e) { log.push(e.message); } try { new Blob(['x'], {get endings() { throw new Error('endings first'); }, get type() { log.push('late type'); return ''; }}); } catch (e) { log.push(e.message); } console.log(log.join(','))"], 0],
    // `slice`.
    ["", [show + "const b = new Blob(['hello world'], {type: 'Text/Plain'}); for (const f of [() => b, () => b.slice(), () => b.slice(6), () => b.slice(-5), () => b.slice(2, 4), () => b.slice(4, 2), () => b.slice(0, 100), () => b.slice(-100, -3), () => b.slice(0, -1, 'X/Y'), () => b.slice(1.7, 3.2), () => b.slice(1.5, 2.5), () => b.slice(0.5, 3.5), () => b.slice(-1.5), () => b.slice('2', '4'), () => b.slice(NaN, Infinity), () => b.slice(-Infinity, 2), () => b.slice(undefined, undefined, undefined), () => b.slice(0, 5, null), () => b.slice(0, 5, 'é'), () => b.slice(0, 5, 'A B'), () => b.slice(null, true), () => b.slice({valueOf() { return 3; }}), () => b.slice(2 ** 53, 2 ** 64), () => b.slice(0, 0)]) console.log(show(f))"], 0],
    ["", [texts + "const b = new Blob(['hello world']); const e = new Blob(['é€😀']); texts([b.slice(6), b.slice(-5, -1), b.slice(1.5, 2.5), e.slice(0, 1), e.slice(1, 2), e.slice(2), e.slice(3, 6), e.slice(5), new Blob([e.slice(0, 2), e.slice(2, 4)]), new Blob(['\\uFEFFab']).slice(0, 4), new Blob(['x\\uFEFFab']).slice(1), b.slice(3).slice(1, 3)])"], 0],
    // `text()`: a promise, settled after the script and its microtasks.
    ["", ["const log = []; const b = new Blob(['abc']); const p = b.text(); console.log(p instanceof Promise, Object.prototype.toString.call(p), p === b.text()); p.then((t) => { log.push('text ' + t); }); Promise.resolve().then(() => log.push('micro')); log.push('sync'); setTimeout(() => console.log(log.join(' | ')), 50)"], 100],
    ["", ["const t = (f) => { try { const v = f(); return v instanceof Promise ? v.then((x) => 'fulfilled ' + x, (e) => 'rejected ' + e.name + ': ' + e.message) : Promise.resolve('returned ' + v); } catch (e) { return Promise.resolve('threw ' + e.name + ': ' + e.message); } }; const g = (k) => Object.getOwnPropertyDescriptor(Blob.prototype, k).get; Promise.all([() => Blob.prototype.text.call({}), () => Blob.prototype.text.call(document), () => new Blob(['ok']).text(1, 2), () => Blob.prototype.slice.call({}), () => g('size').call({}), () => g('type').call(window), () => g('size').call(new Blob(['ab']))].map(t)).then((r) => console.log(r.join('\\n')))"], 50],
    ["", ["'use strict'; const b = new Blob(['ab'], {type: 'x/y'}); for (const f of [() => { b.size = 1; }, () => { b.type = 'z'; }]) { try { f(); console.log('no error'); } catch (e) { console.log(e.name + ': ' + e.message); } } b.own = 1; console.log(b.size, b.type, b.own, Object.keys(b).join())"], 0],
  ];
  const run = ([body, scripts, wait], index) => new Promise((resolve) => {
    const lines = [];
    const key = "__dom" + index;
    window[key] = (line) => lines.push(line);
    const prelude = "console.log = (...a) => parent." + key + "('log\\t' + a.map(String).join(' '));"
      + "addEventListener('error', (e) => parent." + key + "('error\\t' + (e.error !== null && typeof e.error === 'object' && 'name' in e.error ? Error.prototype.toString.call(e.error) : String(e.error))));";
    const tag = (source) => "<scr" + "ipt>" + source.replace(/<\/script/gi, "<\\/script") + "</scr" + "ipt>";
    const frame = document.createElement("iframe");
    frame.srcdoc = "<!doctype html><html><head>" + tag(prelude) + "</head><body>" + body + scripts.map(tag).join("") + "</body></html>";
    document.body.appendChild(frame);
    setTimeout(() => {
      const doc = frame.contentDocument;
      for (const script of [...doc.body.querySelectorAll("script")]) script.remove();
      lines.push("body\t" + doc.body.innerHTML);
      frame.remove();
      delete window[key];
      resolve(JSON.stringify(body) + "\t" + JSON.stringify(scripts) + "\t" + wait + "\t" + JSON.stringify(lines.join("\n")));
    }, wait + 300);
  });
  const rows = [];
  for (let start = 0; start < cases.length; start += 4) {
    rows.push(...await Promise.all(cases.slice(start, start + 4).map((c, i) => run(c, start + i))));
  }
  return rows.join("\n") + "\n";
})()
