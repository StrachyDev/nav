// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/ua-data.tsv: `navigator.userAgentData` and the
// `NavigatorUAData` interface, in a secure context (a page served over
// HTTP from the loopback address), run by a browser, Chromium, with the
// harness of tests/data/gen-dom.js: run this file's text in the console of
// such a page. The rows hold the shape only: the interface, the objects
// and arrays made, the descriptors, the keys of what `toJSON` and
// `getHighEntropyValues` give and in which order, the rejections, and
// when the promise settles against timers. Values that describe the
// browser (its brands and versions, its platform) are not here, except
// those Nav and Chromium share by definition (`mobile` false on a
// computer, `model` empty, `bitness` 64 and `wow64` false for a 64-bit
// build): the Rust tests check Nav's own values. What Nav refuses (changes
// to the frozen `brands`, the hints it cannot answer honestly) is not here
// either: see the refusals in tests/dom.rs and docs/compilation.md (M6al).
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
  // The shape of a list of brands: each a plain object of two strings,
  // the list and its objects open to changes.
  const brands = "const brands = (list) => { const before = list.length; list.push({}); const grew = list.length === before + 1; list.pop(); const first = list[0]; const kept = first.brand; first.brand = 'changed'; const changed = first.brand === 'changed'; first.brand = kept; return [Array.isArray(list), grew, changed, list.length > 0, list.every((b) => Object.getPrototypeOf(b) === Object.prototype && Object.keys(b).join(',') === 'brand,version' && typeof b.brand === 'string' && typeof b.version === 'string' && b.brand.length > 0 && b.version.length > 0)].join(' '); };";
  const shape = brands + "const shape = (v) => Object.keys(v).map((k) => k + ':' + (k === 'brands' || k === 'fullVersionList' ? brands(v[k]) : Array.isArray(v[k]) ? 'array' : typeof v[k] + (['mobile', 'model', 'bitness', 'wow64'].includes(k) ? ' ' + JSON.stringify(v[k]) : ''))).join(' | ');";
  const cases = [
    ["", [probe + "console.log(probe('NavigatorUAData', false))"], 0],
    ["", ["const u = navigator.userAgentData; console.log([typeof u, u === navigator.userAgentData, u instanceof NavigatorUAData, Object.getPrototypeOf(u) === NavigatorUAData.prototype, Object.prototype.toString.call(u), String(u), Object.getOwnPropertyNames(u).length, 'userAgentData' in navigator, isSecureContext, u.constructor === NavigatorUAData, typeof u.mobile, u.mobile, typeof u.platform, u.platform.length > 0, u.platform === navigator.userAgentData.platform].join(' | '))"], 0],
    ["", [flags + "console.log(flags(Object.getOwnPropertyDescriptor(Navigator.prototype, 'userAgentData'))); for (const k of ['brands', 'mobile', 'platform', 'getHighEntropyValues', 'toJSON']) console.log(k, flags(Object.getOwnPropertyDescriptor(NavigatorUAData.prototype, k)))"], 0],
    // `brands`: a new frozen array each time, of plain objects that are
    // not frozen. What freezing it changes (writes) is refused by Nav.
    ["", ["const u = navigator.userAgentData; const b = u.brands; const entry = (x) => Object.getPrototypeOf(x) === Object.prototype && Object.keys(x).join(',') === 'brand,version' && typeof x.brand === 'string' && typeof x.version === 'string' && x.brand.length > 0 && x.version.length > 0; console.log(Array.isArray(b), b.length > 0, b.every(entry), b === u.brands, b === navigator.userAgentData.brands, b[0] === u.brands[0], JSON.stringify(b) === JSON.stringify(u.toJSON().brands), JSON.stringify(Object.getOwnPropertyDescriptor(b[0], 'version')).replace(/\"value\":\"[^\"]*\"/, 'V'), Object.getOwnPropertyNames(b).length === b.length + 1, Object.keys(b).length === b.length, Object.getPrototypeOf(b) === Array.prototype, b.map((x) => typeof x.brand).every((t) => t === 'string'), [...b].length === b.length, b.slice().length === b.length, typeof b.map); b[0].brand = 'changed'; console.log(b[0].brand, u.brands[0].brand === 'changed')"], 0],
    ["", [shape + "const u = navigator.userAgentData; const j = u.toJSON(); console.log(shape(j)); j.extra = 1; const k = u.toJSON(); console.log(j === k, j.extra, j.brands === k.brands, j.brands[0] === k.brands[0], Object.getPrototypeOf(j) === Object.prototype, JSON.stringify(u) === JSON.stringify(k), j.mobile === u.mobile, j.platform === u.platform, u.toJSON.length, JSON.stringify(Object.getOwnPropertyDescriptor(k, 'mobile')))"], 0],
    // `getHighEntropyValues`: always `brands`, `mobile` and `platform`,
    // then the hints asked for, keys in their order; unknown ones ignored.
    ["", [shape + "const u = navigator.userAgentData; const lists = [[], ['bitness'], ['model', 'bitness', 'wow64', 'uaFullVersion', 'fullVersionList'], ['wow64', 'wow64', 'x', 'brands', 'mobile', 'platform', ''], new Set(['model']), 'string'.split('-'), new Map([['bitness', 1]])]; const done = lists.map((h) => u.getHighEntropyValues(h)); Promise.all(done).then((all) => { for (const v of all) console.log(shape(v)); all[0].extra = 1; console.log(all[0].extra, all[0].brands === all[1].brands, all[0] === all[1], all[2].fullVersionList.length === all[2].brands.length, all[2].uaFullVersion.length > 0, JSON.stringify(all[1].brands) === JSON.stringify(u.toJSON().brands), all[2].fullVersionList.every((b, i) => b.brand === all[2].brands[i].brand)); })"], 0],
    ["", ["const u = navigator.userAgentData; const t = (h) => { try { const p = h === 'none' ? u.getHighEntropyValues() : u.getHighEntropyValues(h); return p.then((v) => 'fulfilled ' + Object.keys(v).join(','), (e) => 'rejected ' + e.name + ': ' + e.message); } catch (e) { return Promise.resolve('threw ' + e.name + ': ' + e.message); } }; Promise.all(['none', undefined, null, 5, 'bitness', {}, {length: 1, 0: 'model'}, [5], [null], [{toString() { return 'model'; }}], [Symbol('s')], ['model', Symbol('s')], true].map(t)).then((r) => console.log(r.join('\\n')))"], 0],
    ["", ["const u = navigator.userAgentData; const p = u.getHighEntropyValues([]); console.log(p instanceof Promise, Object.prototype.toString.call(p), p === u.getHighEntropyValues([])); const g = Object.getOwnPropertyDescriptor(NavigatorUAData.prototype, 'mobile').get; for (const f of [() => g.call({}), () => g.call(navigator), () => u.toJSON.call({}), () => Object.getOwnPropertyDescriptor(Navigator.prototype, 'userAgentData').get.call({}), () => Object.getOwnPropertyDescriptor(NavigatorUAData.prototype, 'brands').get.call({})]) { try { f(); console.log('returned'); } catch (e) { console.log(e.name, e.message); } } let r; try { r = u.getHighEntropyValues.call({}, []); console.log('no throw', r instanceof Promise); r.then(() => console.log('fulfilled'), (e) => console.log('rejected', e.name, e.message)); } catch (e) { console.log('threw', e.name, e.message); }"], 0],
    // When the promise settles: a task queued by the call.
    ["", ["const log = []; const u = navigator.userAgentData; setTimeout(() => log.push('timer before'), 0); u.getHighEntropyValues(['model']).then(() => log.push('ua')); setTimeout(() => log.push('timer after'), 0); Promise.resolve().then(() => log.push('micro')); log.push('sync'); setTimeout(() => console.log(log.join(' ')), 20)"], 50],
    ["", ["const log = []; const u = navigator.userAgentData; u.getHighEntropyValues([]).then(() => { log.push('first'); u.getHighEntropyValues([]).then(() => log.push('nested')); setTimeout(() => log.push('timer in first'), 0); }); u.getHighEntropyValues([]).then(() => log.push('second')); setTimeout(() => console.log(log.join(' ')), 20)"], 50],
    ["", ["const log = []; setTimeout(() => { log.push('outer'); navigator.userAgentData.getHighEntropyValues([]).then(() => log.push('ua')); setTimeout(() => log.push('inner'), 0); }, 0); setTimeout(() => log.push('second timer'), 0); setTimeout(() => console.log(log.join(' ')), 20)"], 50],
    ["", ["'use strict'; const u = navigator.userAgentData; for (const f of [() => { u.mobile = true; }, () => { u.brands = []; }, () => { u.platform = 'x'; }, () => { navigator.userAgentData = 1; }, () => { isSecureContext = false; }]) { try { f(); console.log('no error'); } catch (e) { console.log(e.name, e.message); } } console.log(u.mobile, isSecureContext)"], 0],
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
