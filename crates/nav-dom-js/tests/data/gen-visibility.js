// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/visibility.tsv: the visibility of a page as the
// document gives it to scripts (`visibilityState`, `hidden`, the legacy
// `webkitVisibilityState` and `webkitHidden`, `onvisibilitychange`), in a
// page that is visible, run by a browser, Chromium, with the harness of
// tests/data/gen-dom.js: run this file's text in the console of a page
// served over HTTP, with the page shown. The rows hold only for a visible
// page: the generator checks it before and after, and returns an error
// line instead of rows otherwise. Each `srcdoc` frame has the visibility
// of the page around it. Nav fires no `visibilitychange` of its own (the
// state the embedder gives is fixed for the page's life): the dispatch
// here is a script's. What Nav refuses (every member without a state from
// the embedder) is not here: see the refusals in tests/dom.rs and
// docs/compilation.md (M6ah).
(async () => {
  if (document.visibilityState !== "visible") return "error: the page is not visible\n";
  const flags = "const flags = (d) => d === undefined ? 'none' : ('value' in d ? 'data' : 'accessor' + (d.get ? ' get ' + d.get.name + ' ' + d.get.length : '') + (d.set ? ' set ' + d.set.name + ' ' + d.set.length : '')) + (d.writable ? ' w' : '') + (d.enumerable ? ' e' : '') + (d.configurable ? ' c' : '');";
  const cases = [
    ["", ["console.log(document.visibilityState, document.hidden, document.webkitVisibilityState, document.webkitHidden, typeof document.visibilityState, typeof document.hidden)"], 0],
    ["", [flags + "for (const n of ['visibilityState', 'hidden', 'webkitVisibilityState', 'webkitHidden', 'onvisibilitychange']) console.log(n, flags(Object.getOwnPropertyDescriptor(Document.prototype, n)), Object.prototype.hasOwnProperty.call(document, n), n in document, n in window, Object.prototype.hasOwnProperty.call(HTMLDocument.prototype, n))"], 0],
    ["", ["const g = Object.getOwnPropertyDescriptor(Document.prototype, 'visibilityState').get; for (const r of [{}, window, document.body, undefined, null]) { try { console.log(g.call(r)); } catch (e) { console.log(e.name, e.message); } } console.log(g.call(document), Object.getOwnPropertyDescriptor(Document.prototype, 'hidden').get.call(document))"], 0],
    ["", ["document.visibilityState = 'hidden'; document.hidden = true; console.log(document.visibilityState, document.hidden, Object.prototype.hasOwnProperty.call(document, 'hidden'))", "'use strict'; for (const f of [() => { document.visibilityState = 'hidden'; }, () => { document.hidden = 1; }, () => { document.webkitHidden = 1; }]) { try { f(); console.log('no error'); } catch (e) { console.log(e.name, e.message); } }"], 0],
    ["", ["console.log(document.onvisibilitychange, window.onvisibilitychange, 'onvisibilitychange' in document.body); const log = []; document.onvisibilitychange = (e) => log.push('handler ' + e.type + ' ' + (this === window)); addEventListener('visibilitychange', (e) => log.push('window ' + e.eventPhase + ' ' + (e.target === document))); document.addEventListener('visibilitychange', (e) => log.push('document ' + e.eventPhase + ' ' + e.isTrusted)); console.log(typeof document.onvisibilitychange, document.dispatchEvent(new Event('visibilitychange', {bubbles: true})), log.join(', '), document.visibilityState); log.splice(0, log.length); document.dispatchEvent(new Event('visibilitychange')); console.log(log.join(', ')); document.onvisibilitychange = null; console.log(document.onvisibilitychange)"], 0],
    ["", ["const log = []; document.addEventListener('visibilitychange', () => log.push('change')); setTimeout(() => console.log(log.length, document.visibilityState, document.hidden), 200)"], 200],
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
  if (document.visibilityState !== "visible") return "error: the page was hidden while the cases ran\n";
  return rows.join("\n") + "\n";
})()
