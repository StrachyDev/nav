// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/image.tsv: the named constructor `Image` and the
// element it makes, run by a browser, Chromium, with the harness of
// tests/data/gen-dom.js: run this file's text in the console of a page
// served over HTTP. What Nav refuses (`src`, the `load` and `error`
// listeners of images, `complete`, `naturalWidth`, `decode`, `width` and
// `height` read as properties) is not here: see the refusals in
// tests/dom.rs and docs/compilation.md (M6ag).
(async () => {
  const cases = [
    ["", ["const flags = (d) => ('value' in d ? 'data' : 'accessor') + (d.writable ? ' w' : '') + (d.enumerable ? ' e' : '') + (d.configurable ? ' c' : ''); let call; try { Image(); } catch (e) { call = e.name + ': ' + e.message; } console.log([typeof Image, Image.name, Image.length, flags(Object.getOwnPropertyDescriptor(window, 'Image')), flags(Object.getOwnPropertyDescriptor(Image, 'prototype')), Image.prototype === HTMLImageElement.prototype, Object.getPrototypeOf(Image) === Function.prototype, Function.prototype.toString.call(Image), HTMLImageElement.prototype.constructor === HTMLImageElement, Object.getOwnPropertyNames(Image).sort().join(), call, Object.prototype.hasOwnProperty.call(Image.prototype, 'constructor'), Image === HTMLImageElement].join(' | '))"], 0],
    ["", ["const i = new Image(); console.log([i.tagName, i.localName, i.namespaceURI, i.nodeName, i.nodeType, i.parentNode, Object.prototype.toString.call(i), String(i), i instanceof HTMLImageElement, i instanceof HTMLElement, i instanceof Image, i.constructor === HTMLImageElement, Object.getPrototypeOf(i) === Image.prototype, i.getAttribute('width'), i.getAttribute('height'), i.hasAttribute('width'), i.hasAttribute('src'), i.firstChild, i.id, i.className, new Image() === new Image(), new Image instanceof HTMLImageElement].join(' | '))"], 0],
    ["", ["const show = (i) => JSON.stringify([i.getAttribute('width'), i.getAttribute('height')]); for (const args of [[5], [5, 6], [5.7, 6.2], [-1, -2], ['7', '08'], [null, null], [undefined, 4], [4, undefined], [NaN, Infinity], [-Infinity, 0], [2 ** 32 + 3, 2 ** 31], [-(2 ** 32) - 1, 1e21], [true, false], ['', ' 3 '], ['x', '0x10'], [{valueOf() { return 9; }}, [12]], [[], [1, 2]], [0, -0], [4294967295, 4294967296], [5, 6, 7], [undefined], [undefined, undefined], [undefined, undefined, 3], [5, undefined, undefined]]) console.log(JSON.stringify(args.map(String)), show(new Image(...args)))"], 0],
    ["<div id=d></div>", ["const d = document.getElementById('d'); d.appendChild(new Image()); d.appendChild(new Image(3)); d.appendChild(new Image(3, 4)); const i = new Image(1, 2); i.setAttribute('alt', 'a'); d.appendChild(i); console.log(d.innerHTML, d.firstChild.parentNode === d, d.childElementCount)"], 0],
    ["", ["const log = []; const w = {valueOf() { log.push('width'); return 2; }}; const h = {valueOf() { log.push('height'); return 3; }}; const i = new Image(w, h); console.log(log.join(), i.getAttribute('width'), i.getAttribute('height')); try { new Image({valueOf() { throw new Error('width fails'); }}, {valueOf() { log.push('late'); return 1; }}); } catch (e) { console.log(e.message, log.join()); } try { new Image(Symbol('s')); } catch (e) { console.log(e.name, e.message); } try { new Image(1, Symbol('s')); } catch (e) { console.log(e.name, e.message); }"], 0],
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
