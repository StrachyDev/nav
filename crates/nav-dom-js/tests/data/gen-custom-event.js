// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/custom-event.tsv: `CustomEvent`, its constructor,
// `detail`, `initCustomEvent`, `document.createEvent('CustomEvent')` and
// the dispatch of such events, run by a browser, Chromium, with the
// harness of tests/data/gen-dom.js: run this file's text in the console of
// a page served over HTTP. What Nav refuses (the `DOMException` of
// `dispatchEvent` for an event not initialized or being dispatched) is not
// here: see the refusals in tests/dom.rs and docs/compilation.md (M6ak).
(async () => {
  const tree = "<div id=outer><p id=mid><span id=s>x</span></p></div>";
  // The probe of tests/data/gen-interfaces.js.
  const probe = "const flags = (d) => d === undefined ? 'none' : ('value' in d ? 'data' : 'accessor') + (d.writable ? ' w' : '') + (d.enumerable ? ' e' : '') + (d.configurable ? ' c' : '');"
    + "const thrown = (f) => { try { f(); return 'returned'; } catch (e) { return e.name + ': ' + e.message; } };"
    + "const probe = (n, constructs) => { const I = window[n]; const P = I.prototype; const parent = Object.getPrototypeOf(I) === Function.prototype ? '(Function.prototype)' : Object.getPrototypeOf(I).name;"
    + " const pp = Object.getPrototypeOf(P); const above = pp === Object.prototype ? '(Object.prototype)' : Object.prototype.toString.call(pp);"
    + " const statics = Object.getOwnPropertyNames(I).sort().map((k) => { const d = Object.getOwnPropertyDescriptor(I, k); return typeof d.value === 'number' ? k + '=' + d.value + ' ' + flags(d) : k; });"
    + " const constants = Object.getOwnPropertyNames(P).filter((k) => /^[A-Z][A-Z_0-9]+$/.test(k) && typeof Object.getOwnPropertyDescriptor(P, k).value === 'number').sort().map((k) => k + '=' + Object.getOwnPropertyDescriptor(P, k).value + ' ' + flags(Object.getOwnPropertyDescriptor(P, k)));"
    + " return [n, typeof I, I.name, I.length, flags(Object.getOwnPropertyDescriptor(window, n)), flags(Object.getOwnPropertyDescriptor(I, 'prototype')), flags(Object.getOwnPropertyDescriptor(P, 'constructor')), P.constructor === I, flags(Object.getOwnPropertyDescriptor(P, Symbol.toStringTag)), P[Symbol.toStringTag], parent, above, Object.prototype.toString.call(P), Object.getOwnPropertySymbols(I).length, Function.prototype.toString.call(I), thrown(() => I()), constructs ? '(constructs)' : thrown(() => new I()), statics.join(','), constants.join(','), Object.getOwnPropertyNames(P).sort().join(',')].join(' | '); };";
  const flags = "const flags = (d) => d === undefined ? 'none' : ('value' in d ? 'data ' + typeof d.value + (typeof d.value === 'function' ? ' ' + d.value.name + ' ' + d.value.length : '') : 'accessor' + (d.get ? ' get ' + d.get.name + ' ' + d.get.length : '') + (d.set ? ' set ' + d.set.name + ' ' + d.set.length : '')) + (d.writable ? ' w' : '') + (d.enumerable ? ' e' : '') + (d.configurable ? ' c' : '');";
  const state = "const state = (e) => [JSON.stringify(e.type), e.bubbles, e.cancelable, e.composed, e.isTrusted, e.eventPhase, e.target, e.currentTarget, e.defaultPrevented, typeof e.timeStamp, e.detail === null ? 'null' : typeof e.detail === 'object' ? 'object' : typeof e.detail + ' ' + String(e.detail)].join(' ');";
  const cases = [
    ["", [probe + "console.log(probe('CustomEvent', true))"], 0],
    ["", [flags + "for (const n of ['detail', 'initCustomEvent']) console.log(n, flags(Object.getOwnPropertyDescriptor(CustomEvent.prototype, n)), n in Event.prototype); const e = new CustomEvent('x'); console.log(Object.getOwnPropertyNames(e).join(','), Object.prototype.toString.call(e), String(e), e instanceof CustomEvent, e instanceof Event, Object.getPrototypeOf(e) === CustomEvent.prototype, e.constructor === CustomEvent, Object.getPrototypeOf(CustomEvent) === Event, Object.getPrototypeOf(CustomEvent.prototype) === Event.prototype, new CustomEvent('a') === new CustomEvent('a'))"], 0],
    // The constructor: the type, then the dictionary in its order.
    ["", [state + "const t = (f) => { try { return state(f()); } catch (x) { return x.name + ': ' + x.message; } }; const o = {k: 1}; for (const f of [() => new CustomEvent('x'), () => new CustomEvent('x', {}), () => new CustomEvent('x', {detail: 5}), () => new CustomEvent('x', {detail: 'text', bubbles: 1, cancelable: 'a', composed: {}}), () => new CustomEvent('x', {detail: null}), () => new CustomEvent('x', {detail: undefined}), () => new CustomEvent('x', {detail: o}), () => new CustomEvent('x', {detail: false}), () => new CustomEvent('x', null), () => new CustomEvent('x', undefined), () => new CustomEvent('x', 5), () => new CustomEvent('x', 'str'), () => new CustomEvent('x', true), () => new CustomEvent('x', Symbol('s')), () => new CustomEvent('x', () => 0), () => new CustomEvent('x', [1]), () => new CustomEvent(5), () => new CustomEvent(null), () => new CustomEvent(undefined), () => new CustomEvent({toString() { return 'obj'; }}), () => new CustomEvent(Symbol('s')), () => new CustomEvent(), () => CustomEvent('x')]) console.log(t(f)); console.log(new CustomEvent('x', {detail: o}).detail === o, new CustomEvent('x', {detail: Symbol.iterator}).detail === Symbol.iterator)"], 0],
    ["", ["const log = []; const init = {get detail() { log.push('detail'); return 7; }, get composed() { log.push('composed'); return true; }, get bubbles() { log.push('bubbles'); return true; }, get cancelable() { log.push('cancelable'); return false; }, get other() { log.push('other'); return 1; }}; const e = new CustomEvent({toString() { log.push('type'); return 'y'; }}, init); console.log(log.join(','), e.type, e.bubbles, e.cancelable, e.composed, e.detail); try { new CustomEvent('x', {get detail() { throw new Error('boom'); }}); } catch (x) { console.log(x.message); } try { new CustomEvent({toString() { throw new Error('type first'); }}, {get bubbles() { log.push('late'); return true; }}); } catch (x) { console.log(x.message, log.length); }"], 0],
    // `initCustomEvent`, and `createEvent`.
    ["", [state + "for (const n of ['CustomEvent', 'customevent', 'CUSTOMEVENT']) console.log(n, state(document.createEvent(n)), Object.prototype.toString.call(document.createEvent(n))); const e = document.createEvent('CustomEvent'); e.initCustomEvent('a'); console.log(state(e)); e.initCustomEvent('b', true, 1, 'd'); console.log(state(e)); e.initCustomEvent('c', 0, '', undefined); console.log(state(e)); const o = []; e.initCustomEvent(5, true, true, o); console.log(state(e), e.detail === o); try { e.initCustomEvent(); } catch (x) { console.log(x.name, x.message); } e.initEvent('plain', false, false); console.log(state(e), e.detail === o)"], 0],
    ["", [state + "const e = new CustomEvent('x', {detail: 1}); e.initCustomEvent('y', true, true, 2); console.log(state(e)); e.initCustomEvent('z'); console.log(state(e)); const t = (f) => { try { f(); return 'returned'; } catch (x) { return x.name + ': ' + x.message; } }; console.log(t(() => CustomEvent.prototype.initCustomEvent.call(new Event('x'), 'y')), t(() => Object.getOwnPropertyDescriptor(CustomEvent.prototype, 'detail').get.call(new Event('x'))), t(() => Object.getOwnPropertyDescriptor(CustomEvent.prototype, 'detail').get.call({})), t(() => Event.prototype.preventDefault.call(e)))"], 0],
    ["", ["const e = new CustomEvent('x', {detail: 1}); e.detail = 2; console.log(e.detail, Object.prototype.hasOwnProperty.call(e, 'detail'));", "'use strict'; const f = new CustomEvent('x', {detail: 1}); try { f.detail = 2; } catch (x) { console.log(x.name, x.message); } console.log(f.detail)"], 0],
    // Dispatch.
    [tree, ["const s = document.getElementById('s'); const detail = {n: 1}; const e = new CustomEvent('ping', {bubbles: true, cancelable: true, detail}); const log = []; s.addEventListener('ping', function (ev) { log.push('s ' + (ev === e) + ' ' + ev.eventPhase + ' ' + (this === s) + ' ' + ev.isTrusted + ' ' + (ev.detail === detail)); ev.detail.n++; }); document.getElementById('outer').addEventListener('ping', (ev) => { log.push('outer ' + ev.eventPhase + ' ' + ev.detail.n); ev.preventDefault(); }); window.addEventListener('ping', (ev) => log.push('window ' + ev.detail.n)); console.log(s.dispatchEvent(e), log.join(' | '), e.defaultPrevented, e.eventPhase, e.target === s, detail.n)"], 0],
    [tree, ["const s = document.getElementById('s'); const log = []; s.addEventListener('ping', (ev) => { log.push('in ' + ev.detail); ev.initCustomEvent('changed', false, false, 'new'); log.push('after ' + ev.type + ' ' + ev.detail); }); document.body.addEventListener('ping', (ev) => log.push('body ' + ev.detail)); const e = new CustomEvent('ping', {bubbles: true, detail: 'old'}); s.dispatchEvent(e); console.log(log.join(' | '), e.type, e.detail)"], 0],
    [tree, ["const s = document.getElementById('s'); const e = document.createEvent('CustomEvent'); e.initCustomEvent('ping', true, true, 'via create'); const log = []; document.body.addEventListener('ping', (ev) => log.push(ev.detail, ev.eventPhase, ev.isTrusted)); console.log(s.dispatchEvent(e), log.join(' ')); setTimeout(() => { s.dispatchEvent(e); console.log('again', log.join(' ')); }, 5)"], 20],
    [tree, ["const s = document.getElementById('s'); s.onping = () => console.log('not a handler'); s.addEventListener('click', (ev) => console.log('click', ev.detail, ev instanceof CustomEvent, ev.isTrusted)); s.dispatchEvent(new CustomEvent('click', {detail: 3})); s.dispatchEvent(new CustomEvent('ping'))"], 0],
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
