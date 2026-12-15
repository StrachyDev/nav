// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/intersection-observer.tsv: the interfaces
// `IntersectionObserver` and `IntersectionObserverEntry` as feature
// detection sees them, the constructor's checks of its callback and of its
// options, and what an observer that observes nothing answers (its
// attributes, `unobserve`, `disconnect`, `takeRecords`), run by a browser,
// Chromium, with the harness of tests/data/gen-dom.js: run this file's text
// in the console of a page served over HTTP. What Nav refuses (`observe`
// of an element, which needs layout; the margins it does not parse; the
// options that throw a `DOMException`; the members of entries) is not
// here: see the refusals in tests/dom.rs and docs/compilation.md (M6am).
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
  // What an observer says of itself, or what making it threw.
  const show = "const show = (f) => { try { const io = f(); return [JSON.stringify(io.rootMargin), JSON.stringify(io.scrollMargin), JSON.stringify(io.thresholds), io.delay, io.trackVisibility, io.root === null ? 'null' : Object.prototype.toString.call(io.root)].join(' '); } catch (e) { return e.name + ': ' + e.message; } };";
  const cases = [
    ["", [probe + "console.log(probe('IntersectionObserver', true)); console.log(probe('IntersectionObserverEntry', false))"], 0],
    // Feature detection.
    ["", ["const E = IntersectionObserverEntry.prototype; console.log(['IntersectionObserver' in window, typeof IntersectionObserver, 'IntersectionObserverEntry' in window, typeof IntersectionObserverEntry, 'intersectionRatio' in E, 'isIntersecting' in E, 'isVisible' in E, 'boundingClientRect' in E, 'target' in E, 'time' in E, 'rootBounds' in E, 'intersectionRect' in E, 'thresholds' in IntersectionObserver.prototype, 'trackVisibility' in IntersectionObserver.prototype, typeof window.IntersectionObserver.prototype.observe].join(' '))"], 0],
    ["", [flags + "for (const k of ['root', 'rootMargin', 'scrollMargin', 'thresholds', 'delay', 'trackVisibility', 'observe', 'unobserve', 'disconnect', 'takeRecords']) console.log(k, flags(Object.getOwnPropertyDescriptor(IntersectionObserver.prototype, k)))"], 0],
    // The callback, then the options.
    ["<p id=p></p>", [show + "for (const f of [() => new IntersectionObserver(), () => new IntersectionObserver(5), () => new IntersectionObserver(null), () => new IntersectionObserver(undefined), () => new IntersectionObserver({}), () => new IntersectionObserver('f'), () => new IntersectionObserver(Symbol('s')), () => new IntersectionObserver(() => 0), () => new IntersectionObserver(function () {}), () => new IntersectionObserver(class {}), () => new IntersectionObserver(() => 0, undefined), () => new IntersectionObserver(() => 0, null), () => new IntersectionObserver(() => 0, 5), () => new IntersectionObserver(() => 0, 'x'), () => new IntersectionObserver(() => 0, () => 0), () => IntersectionObserver(() => 0)]) console.log(show(f))"], 0],
    ["<p id=p></p>", [show + "const io = (o) => () => new IntersectionObserver(() => 0, o); for (const root of [null, undefined, document, document.body, document.getElementById('p'), document.createElement('div'), document.createElementNS('http://www.w3.org/2000/svg', 'g'), window, {}, 5, 'x', document.createTextNode('t'), document.createComment('c')]) console.log(show(io({root}))); const p = document.getElementById('p'); const o = new IntersectionObserver(() => 0, {root: p}); console.log(o.root === p, o.root === o.root, new IntersectionObserver(() => 0, {root: document}).root === document)"], 0],
    ["", [show + "for (const m of ['', '10px', '10px 20px', '1px 2px 3px', '1px 2px 3px 4px', '5%', '-10px', '1.5px', '1.50px', '10.0px', '0px', '-0px', '-1.5px', '-0.5px', '.5px', '+1px', '10PX', '10Px', '5%  -3px', ' 10px ', '10px\\t20px\\n30px', '0.1%', '100.5%', '1.1%', '12.3456%', '-5%', '007px', '00.10%', '99999px', '-12.34%', '0%']) console.log(JSON.stringify(m), show(() => new IntersectionObserver(() => 0, {rootMargin: m})), show(() => new IntersectionObserver(() => 0, {scrollMargin: m})))"], 0],
    ["", [show + "for (const threshold of [undefined, null, 0, 1, 0.5, 0.2, 1 / 3, 0.1, 1.00000001, true, false, '0.5', '', [], [0.5, 0, 1], [1, 1, 0], [0.25, 0.25], [0.1, 0.7], new Set([0.3]), ['0.2'], [null], [true, false], -0, [-0], -0.1, 1.1, -1e-10, [0, 2], [0.5, -1], NaN, Infinity, -Infinity, [NaN], 'x', {}, Symbol('s'), [Symbol('s')], {length: 1, 0: 0.5}]) console.log(String(threshold === undefined ? 'undefined' : typeof threshold === 'symbol' ? 'symbol' : Array.isArray(threshold) ? '[' + threshold.map(String).join(',') + ']' : threshold), show(() => new IntersectionObserver(() => 0, {threshold})))"], 0],
    ["", [show + "for (const delay of [undefined, 0, 100, 7, '7', 1.5, -1, -1.5, -0.5, 99.9, true, null, '', '1e3', 2 ** 31, NaN, Infinity, 'x', Symbol('s')]) console.log(String(typeof delay === 'symbol' ? 'symbol' : delay), show(() => new IntersectionObserver(() => 0, {delay}))); console.log(show(() => new IntersectionObserver(() => 0, {trackVisibility: true, delay: 100})), show(() => new IntersectionObserver(() => 0, {trackVisibility: 1, delay: 150.5})), show(() => new IntersectionObserver(() => 0, {trackVisibility: 0, delay: 5})), show(() => new IntersectionObserver(() => 0, {trackVisibility: '', delay: 0})))"], 0],
    // The options in their order, and what stops them.
    ["", [show + "const log = []; const options = {get trackVisibility() { log.push('trackVisibility'); return false; }, get threshold() { log.push('threshold'); return [1, 0]; }, get scrollMargin() { log.push('scrollMargin'); return '2px'; }, get rootMargin() { log.push('rootMargin'); return '1px'; }, get root() { log.push('root'); return null; }, get delay() { log.push('delay'); return 3; }, get other() { log.push('other'); return 1; }}; console.log(show(() => new IntersectionObserver(() => 0, options)), log.join(',')); log.splice(0); console.log(show(() => new IntersectionObserver(() => 0, {get root() { log.push('root'); return 5; }, get rootMargin() { log.push('rootMargin'); return ''; }})), log.join(',')); log.splice(0); console.log(show(() => new IntersectionObserver(5, {get root() { log.push('root'); return null; }})), log.length); console.log(show(() => new IntersectionObserver(() => 0, {threshold: 2, delay: NaN})), show(() => new IntersectionObserver(() => 0, {threshold: [0.5, 3], rootMargin: '1px'})), show(() => new IntersectionObserver(() => 0, {get delay() { throw new Error('delay first'); }, root: 5})))"], 0],
    // An observer that observes nothing.
    ["<p id=p></p>", ["const io = new IntersectionObserver(() => 0, {threshold: [0.5, 0]}); const p = document.getElementById('p'); const a = io.thresholds; const r = io.takeRecords(); console.log([io instanceof IntersectionObserver, Object.prototype.toString.call(io), Object.getOwnPropertyNames(io).length, a === io.thresholds, Array.isArray(a), JSON.stringify(a), Object.getPrototypeOf(a) === Array.prototype, r === io.takeRecords(), Array.isArray(r), r.length, io.rootMargin === io.rootMargin, new IntersectionObserver(() => 0) === new IntersectionObserver(() => 0)].join(' ')); r.push(1); console.log(r.length, io.takeRecords().length); for (const f of [() => io.unobserve(p), () => io.unobserve(document.createElement('div')), () => io.disconnect(), () => io.disconnect(1, 2), () => io.unobserve(), () => io.unobserve(5), () => io.unobserve(document), () => io.unobserve(null), () => io.observe(), () => io.observe(5), () => io.observe(document), () => io.takeRecords(1)]) { try { const v = f(); console.log('returned', Array.isArray(v) ? 'array ' + v.length : String(v)); } catch (e) { console.log(e.name + ': ' + e.message); } }"], 0],
    ["", ["const io = new IntersectionObserver(() => 0); const g = (k) => Object.getOwnPropertyDescriptor(IntersectionObserver.prototype, k).get; for (const f of [() => g('root').call({}), () => g('thresholds').call(window), () => IntersectionObserver.prototype.disconnect.call({}), () => IntersectionObserver.prototype.takeRecords.call(document), () => IntersectionObserver.prototype.unobserve.call({}, document.body), () => g('delay').call(io)]) { try { console.log('returned', String(f())); } catch (e) { console.log(e.name + ': ' + e.message); } }", "'use strict'; const io2 = new IntersectionObserver(() => 0); for (const f of [() => { io2.root = null; }, () => { io2.rootMargin = '1px'; }, () => { io2.thresholds = []; }, () => { io2.delay = 1; }]) { try { f(); console.log('no error'); } catch (e) { console.log(e.name + ': ' + e.message); } } console.log(io2.rootMargin)"], 0],
    ["", ["IntersectionObserver.prototype.extra = 1; const io = new IntersectionObserver(() => 0); io.own = 2; console.log(io.extra, io.own, Object.keys(io).join(), IntersectionObserverEntry.length, IntersectionObserver.length)"], 0],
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
