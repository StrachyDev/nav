// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/navigator.tsv: `window.navigator` and the
// `Navigator` interface, run by a browser, Chromium, with the harness of
// tests/data/gen-dom.js: run this file's text in the console of a page
// served over HTTP. The rows hold the shape only: the interface object,
// the sorted own names of its prototype (every member Nav does not provide
// is refused by name), the descriptors of the members Nav provides, the
// strings the HTML standard fixes, and the relations between fields
// (`appVersion` is `userAgent` without its `Mozilla/` prefix). Values that
// depend on the browser, the machine or its settings (the user agent
// string itself, `platform`, `onLine`, `cookieEnabled`, `pdfViewerEnabled`,
// the languages, the processors, the memory) are not here: the Rust tests
// check Nav's own values against their sources. What Nav refuses is not
// here either: see the refusals in tests/dom.rs and docs/compilation.md
// (M6ah).
(async () => {
  const flags = "const flags = (d) => d === undefined ? 'none' : ('value' in d ? 'data ' + typeof d.value : 'accessor' + (d.get ? ' get ' + d.get.name + ' ' + d.get.length : '') + (d.set ? ' set ' + d.set.name + ' ' + d.set.length : '')) + (d.writable ? ' w' : '') + (d.enumerable ? ' e' : '') + (d.configurable ? ' c' : '');";
  // The probe of tests/data/gen-interfaces.js, for `Navigator`.
  const probe = "const flags = (d) => d === undefined ? 'none' : ('value' in d ? 'data' : 'accessor') + (d.writable ? ' w' : '') + (d.enumerable ? ' e' : '') + (d.configurable ? ' c' : '');"
    + "const thrown = (f) => { try { f(); return 'returned'; } catch (e) { return e.name + ': ' + e.message; } };"
    + "const probe = (n, constructs) => { const I = window[n]; const P = I.prototype; const parent = Object.getPrototypeOf(I) === Function.prototype ? '(Function.prototype)' : Object.getPrototypeOf(I).name;"
    + " const pp = Object.getPrototypeOf(P); const above = pp === Object.prototype ? '(Object.prototype)' : Object.prototype.toString.call(pp);"
    + " const statics = Object.getOwnPropertyNames(I).sort().map((k) => { const d = Object.getOwnPropertyDescriptor(I, k); return typeof d.value === 'number' ? k + '=' + d.value + ' ' + flags(d) : k; });"
    + " const constants = Object.getOwnPropertyNames(P).filter((k) => /^[A-Z][A-Z_0-9]+$/.test(k) && typeof Object.getOwnPropertyDescriptor(P, k).value === 'number').sort().map((k) => k + '=' + Object.getOwnPropertyDescriptor(P, k).value + ' ' + flags(Object.getOwnPropertyDescriptor(P, k)));"
    + " return [n, typeof I, I.name, I.length, flags(Object.getOwnPropertyDescriptor(window, n)), flags(Object.getOwnPropertyDescriptor(I, 'prototype')), flags(Object.getOwnPropertyDescriptor(P, 'constructor')), P.constructor === I, flags(Object.getOwnPropertyDescriptor(P, Symbol.toStringTag)), P[Symbol.toStringTag], parent, above, Object.prototype.toString.call(P), Object.getOwnPropertySymbols(I).length, Function.prototype.toString.call(I), thrown(() => I()), constructs ? '(constructs)' : thrown(() => new I()), statics.join(','), constants.join(','), Object.getOwnPropertyNames(P).sort().join(',')].join(' | '); };";
  const provided = "['appCodeName', 'appName', 'appVersion', 'product', 'productSub', 'userAgent', 'vendorSub', 'platform', 'onLine', 'cookieEnabled', 'webdriver', 'pdfViewerEnabled', 'doNotTrack', 'javaEnabled']";
  const cases = [
    ["", [probe + "console.log(probe('Navigator', false))"], 0],
    ["", ["console.log([typeof navigator, navigator === window.navigator, navigator === self.navigator, navigator === globalThis.navigator, navigator === navigator, navigator instanceof Navigator, Object.getPrototypeOf(navigator) === Navigator.prototype, Object.prototype.toString.call(navigator), String(navigator), `${navigator}`, Object.getOwnPropertyNames(navigator).length, Object.getOwnPropertySymbols(navigator).length, 'navigator' in window, 'userAgent' in navigator, Object.keys(navigator).length, navigator.constructor === Navigator].join(' | '))"], 0],
    ["", ["const n = navigator; console.log([n.appCodeName, n.appName, n.product, n.productSub, JSON.stringify(n.vendorSub), typeof n.userAgent, n.userAgent.startsWith('Mozilla/5.0 ('), typeof n.appVersion, n.appVersion.startsWith('5.0 ('), n.appVersion === n.userAgent.slice('Mozilla/'.length), n.userAgent === n.userAgent, typeof n.platform, typeof n.onLine, typeof n.cookieEnabled, typeof n.webdriver, n.webdriver, typeof n.pdfViewerEnabled, n.doNotTrack === null, typeof n.doNotTrack, n.javaEnabled(), n.javaEnabled(1, 2), typeof n.javaEnabled, n.javaEnabled.name, n.javaEnabled.length].join(' | '))"], 0],
    ["", [flags + "for (const k of " + provided + ") console.log(k, flags(Object.getOwnPropertyDescriptor(Navigator.prototype, k)), Object.prototype.hasOwnProperty.call(navigator, k))"], 0],
    ["", ["const before = navigator.userAgent; navigator.userAgent = 'x'; navigator.appName = 'y'; navigator.javaEnabled = 5; console.log(navigator.userAgent === before, navigator.appName, typeof navigator.javaEnabled, Object.prototype.hasOwnProperty.call(navigator, 'javaEnabled')); navigator = 1; console.log(typeof navigator, navigator === window.navigator); console.log(delete navigator.userAgent, navigator.userAgent === before, delete Navigator.prototype.vendorSub, 'vendorSub' in navigator, navigator.vendorSub)", "'use strict'; for (const f of [() => { navigator.userAgent = 'x'; }, () => { navigator.onLine = false; }, () => { navigator = 1; }, () => { window.navigator = 1; }]) { try { f(); console.log('no error'); } catch (e) { console.log(e.name, e.message); } }"], 0],
    ["", ["const get = (k) => Object.getOwnPropertyDescriptor(Navigator.prototype, k).get; for (const [k, r] of [['userAgent', {}], ['userAgent', document], ['appName', window], ['onLine', undefined], ['platform', null], ['userAgent', Object.create(Navigator.prototype)]]) { try { console.log(k, get(k).call(r)); } catch (e) { console.log(k, e.name, e.message); } } try { Navigator.prototype.javaEnabled.call({}); } catch (e) { console.log(e.name, e.message); } console.log(get('appCodeName').call(navigator), Navigator.prototype.javaEnabled.call(navigator))"], 0],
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
