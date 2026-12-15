// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/post-message.tsv: `window.postMessage` to the same
// window, the `MessageEvent` it delivers later as a task, its target
// origins and options, and its order among timers, run by a browser,
// Chromium, with the harness of tests/data/gen-dom.js: run this file's text
// in the console of a page served over HTTP from `http://localhost:8765`,
// the origin the rows name. What Nav refuses (messages that are objects or
// symbols, which the structured clone would copy or reject with a
// `DOMException`; target origins that throw one or that are opaque;
// transfers; `includeUserActivation`; the `MessageEvent` constructor) is
// not here: see the refusals in tests/dom.rs and docs/compilation.md
// (M6ao).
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
  const shown = "const shown = (v) => typeof v === 'string' ? JSON.stringify(v) : v === 0 && 1 / v < 0 ? '-0' : String(v);";
  const cases = [
    ["", [probe + "console.log(probe('MessageEvent', true))"], 0],
    ["", [flags + "for (const k of ['data', 'origin', 'lastEventId', 'source', 'ports', 'userActivation', 'initMessageEvent']) console.log(k, flags(Object.getOwnPropertyDescriptor(MessageEvent.prototype, k))); console.log(typeof window.postMessage, postMessage.name, postMessage.length, 'postMessage' in window, 'onmessage' in window, window.onmessage)"], 0],
    // The event.
    ["", ["const seen = []; addEventListener('message', function (e) { seen.push([Object.prototype.toString.call(e), e instanceof MessageEvent, e instanceof Event, e.type, e.bubbles, e.cancelable, e.composed, e.isTrusted, e.eventPhase, e.target === window, e.currentTarget === window, this === window, JSON.stringify(e.data), e.origin, JSON.stringify(e.lastEventId), e.source === window, Array.isArray(e.ports), e.ports.length, e.ports === e.ports, Object.getPrototypeOf(e.ports) === Array.prototype, e.userActivation, e.defaultPrevented, typeof e.timeStamp, Object.getOwnPropertyNames(e).join(',')].join(' | ')); e.preventDefault(); seen.push(e.defaultPrevented); }); console.log(String(postMessage('hi', '*'))); setTimeout(() => console.log(seen.join('\\n')), 20)"], 50],
    ["", [shown + "const seen = []; onmessage = (e) => seen.push(shown(e.data)); for (const v of ['hi', '', 'é€😀', 0, -0, NaN, Infinity, -1.5, 1e21, true, false, null, undefined]) postMessage(v, '*'); setTimeout(() => console.log(seen.join(' ')), 20)"], 50],
    // Target origins, as strings and options.
    ["", ["const seen = []; onmessage = (e) => seen.push(e.data); const sends = [['*', '*'], ['/', '/'], ['own', 'http://localhost:8765'], ['own path', 'http://localhost:8765/a/b?c#d'], ['upper', 'HTTP://LOCALHOST:8765'], ['other host', 'http://other.example'], ['other scheme', 'https://localhost:8765'], ['other port', 'http://localhost:8766'], ['other address', 'http://127.0.0.1:8765'], ['object', {toString() { return 'http://localhost:8765'; }}], ['options *', {targetOrigin: '*'}], ['options /', {targetOrigin: '/'}], ['options other', {targetOrigin: 'http://other.example'}], ['options none', {}], ['undefined', undefined], ['null', null], ['function', () => 0], ['array', []]]; for (const [label, target] of sends) postMessage(label, target); postMessage('one argument'); postMessage('transfer', '*', []); postMessage('options transfer', {transfer: [], targetOrigin: '*', includeUserActivation: false}); setTimeout(() => console.log(seen.join(' | ')), 20)"], 50],
    ["", ["const t = (f) => { try { return String(f()); } catch (e) { return e.name + ': ' + e.message; } }; for (const f of [() => postMessage(), () => postMessage('x', '*', 5), () => postMessage('x', '*', 'ab'), () => postMessage('x', '*', [5]), () => postMessage('x', '*', [null]), () => postMessage('x', '*', {}), () => postMessage('x', {transfer: 5}), () => postMessage('x', {targetOrigin: Symbol('s')}), () => postMessage('x', Symbol('s'))]) console.log(t(f)); const log = []; postMessage('ordered', {get transfer() { log.push('transfer'); return []; }, get targetOrigin() { log.push('targetOrigin'); return {toString() { log.push('toString'); return '*'; }}; }, get includeUserActivation() { log.push('includeUserActivation'); return false; }, get other() { log.push('other'); return 1; }}); console.log(log.join(','))"], 0],
    // Order: a task queued by the call, among timers, one message per task.
    // The later timer waits 20 ms, not 1: Chromium runs a 1 ms timer as
    // soon as a busy machine has spent that millisecond on the tasks
    // before it, which Nav's clock, on which tasks take no time, never
    // does.
    ["", ["const log = []; onmessage = (e) => { log.push('m' + e.data); Promise.resolve().then(() => log.push('micro ' + e.data)); }; setTimeout(() => log.push('t0'), 0); postMessage('a', '*'); setTimeout(() => { log.push('t0b'); postMessage('in timer', '*'); setTimeout(() => log.push('t0 in timer'), 0); }, 0); postMessage('b', '*'); setTimeout(() => log.push('t20'), 20); log.push('sync'); Promise.resolve().then(() => log.push('micro')); setTimeout(() => console.log(log.join(' ')), 40)"], 50],
    ["", ["const log = []; let n = 0; addEventListener('message', (e) => { log.push('first ' + e.data); Promise.resolve().then(() => log.push('micro ' + e.data)); if (e.data === 'x' && n++ < 2) { postMessage('x', '*'); setTimeout(() => log.push('timer ' + n), 0); } }); addEventListener('message', (e) => log.push('second ' + e.data)); postMessage('x', '*'); setTimeout(() => console.log(log.join(' | ')), 20)"], 50],
    ["", ["const log = []; addEventListener('message', (e) => { log.push('first'); throw new Error('listener failed'); }); addEventListener('message', (e) => log.push('second')); onmessage = () => log.push('handler'); postMessage('x', '*'); setTimeout(() => console.log(log.join(' | ')), 20)"], 50],
    // At the window, its target, listeners run in the order they came,
    // capturing or not; the document is not on the path.
    ["", ["const log = []; addEventListener('message', (e) => log.push('bubble 1 ' + e.eventPhase)); addEventListener('message', (e) => log.push('capture 1 ' + e.eventPhase), true); onmessage = () => log.push('handler'); addEventListener('message', () => log.push('bubble 2')); addEventListener('message', () => log.push('capture 2'), true); document.addEventListener('message', () => log.push('document')); document.addEventListener('message', () => log.push('document capture'), true); postMessage('x', '*'); setTimeout(() => console.log(log.join(' | ')), 20)"], 50],
    ["", ["const log = []; addEventListener('message', (e) => { log.push('listener'); e.stopImmediatePropagation(); }); addEventListener('message', () => log.push('stopped')); addEventListener('message', () => log.push('stopped capture'), true); postMessage('x', '*'); setTimeout(() => console.log(log.join(' | ')), 20)"], 50],
    ["", ["const g = (k) => Object.getOwnPropertyDescriptor(MessageEvent.prototype, k).get; let saved; addEventListener('message', (e) => { saved = e; }); postMessage('x', '*'); setTimeout(() => { for (const f of [() => g('data').call({}), () => g('origin').call(new Event('x')), () => g('ports').call(window), () => g('data').call(saved), () => saved.data, () => saved.ports.length, () => saved.ports === saved.ports, () => saved.eventPhase, () => saved.target === window, () => saved.currentTarget, () => saved.isTrusted]) { try { console.log('returned', String(f())); } catch (e) { console.log(e.name + ': ' + e.message); } } }, 20)", "'use strict'; addEventListener('message', (e) => { for (const f of [() => { e.data = 1; }, () => { e.origin = ''; }, () => { e.source = null; }]) { try { f(); console.log('no error'); } catch (x) { console.log(x.name + ': ' + x.message); } } });"], 50],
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
