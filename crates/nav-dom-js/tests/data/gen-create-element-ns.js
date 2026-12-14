// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/create-element-ns.tsv: `document.createElementNS`,
// the names, namespaces and interfaces of what it makes, and how they
// behave once inserted, run by a browser, Chromium, with the harness of
// tests/data/gen-dom.js: run this file's text in the console of a page
// served over HTTP. What Nav refuses (prefixes, the `DOMException`s, the
// options, the members of SVG and MathML elements) is not here: see the
// refusals in tests/dom.rs and docs/compilation.md (M6ad).
(async () => {
  const SVG = "'http://www.w3.org/2000/svg'";
  const HTML = "'http://www.w3.org/1999/xhtml'";
  const MATH = "'http://www.w3.org/1998/Math/MathML'";
  const show = "const show = (e) => [e.namespaceURI, e.prefix, e.localName, e.tagName, e.nodeName, e.nodeType].join(' | ');";
  const cases = [
    ["", [show + "console.log(show(document.createElementNS(" + HTML + ", 'div')))"], 0],
    ["", [show + "console.log(show(document.createElementNS(" + HTML + ", 'my-el')))"], 0],
    ["", [show + "console.log(show(document.createElementNS(" + HTML + ", 'svg')), show(document.createElement('svg')))"], 0],
    ["", [show + "for (const n of ['svg', 'g', 'path', 'foreignObject', 'linearGradient', 'foo']) console.log(show(document.createElementNS(" + SVG + ", n)))"], 0],
    ["", [show + "for (const n of ['math', 'mi', 'Foo']) console.log(show(document.createElementNS(" + MATH + ", n)))"], 0],
    ["", [show + "console.log(show(document.createElementNS(null, 'Foo')), show(document.createElementNS('', 'x')), show(document.createElementNS(undefined, 'a')))"], 0],
    ["", [show + "console.log(show(document.createElementNS('urn:x', 'Foo')), show(document.createElementNS(5, 'b')), show(document.createElementNS({ toString() { return 'urn:y'; } }, 'c')))"], 0],
    ["", [show + "console.log(show(document.createElementNS(null, null)), show(document.createElementNS(null, undefined)), show(document.createElementNS(" + SVG + ", 'a-b.c_d')))"], 0],
    ["", [show + "console.log(show(document.createElementNS(" + HTML + ".toUpperCase(), 'div')), show(document.createElementNS('http://www.w3.org/2000/svg ', 'svg')))"], 0],
    ["", ["try { document.createElementNS(); } catch (e) { console.log(e.name, e.message); } try { document.createElementNS(" + SVG + "); } catch (e) { console.log(e.name, e.message); }"], 0],
    ["", ["const s = document.createElementNS(" + SVG + ", 'svg'); console.log(s.parentNode); document.body.appendChild(s); console.log(s.parentNode === document.body, document.body.lastChild === s)"], 0],
    ["", ["const s = document.createElementNS(" + SVG + ", 'svg'); s.setAttribute('viewBox', '0 0 24 24'); s.setAttribute('ID', 'icon'); const p = document.createElementNS(" + SVG + ", 'path'); p.setAttribute('d', 'M0 0h24'); s.appendChild(p); document.body.appendChild(s); console.log(s.getAttribute('viewBox'), s.getAttribute('viewbox'), s.hasAttribute('ID'), s.hasAttribute('id'), document.getElementById('icon'))"], 0],
    ["", ["const f = document.createElementNS(" + SVG + ", 'foreignObject'); const d = document.createElementNS(" + HTML + ", 'div'); d.textContent = 'a<b'; f.appendChild(d); const s = document.createElementNS(" + SVG + ", 'svg'); s.appendChild(f); document.body.appendChild(s); console.log(s.firstChild.tagName, s.firstChild.firstChild.tagName, s.textContent, s.childElementCount)"], 0],
    ["", ["const m = document.createElementNS(" + MATH + ", 'math'); m.appendChild(document.createElementNS(" + MATH + ", 'mi')).textContent = 'x'; document.body.appendChild(m); const e = document.createElementNS('urn:x', 'Foo'); e.setAttribute('Bar', '1'); document.body.appendChild(e); document.body.appendChild(document.createElementNS(null, 'Baz'))"], 0],
    ["", ["const e = document.createElementNS(" + HTML + ", 'p'); e.id = 'x'; e.className = 'c'; e.innerHTML = '<b>t</b>'; document.body.appendChild(e); console.log(document.getElementById('x') === e, e.tagName, e.firstChild.tagName, e.className)"], 0],
    ["<p id=p>x</p>", ["const s = document.createElementNS(" + SVG + ", 'svg'); document.body.appendChild(s); console.log(document.querySelector('p').id, document.querySelector('#p') === document.body.firstChild)"], 0],
    ["", ["const g = document.createElementNS(" + SVG + ", 'g'); const m = document.createElementNS(" + MATH + ", 'mi'); const n = document.createElementNS(null, 'x'); console.log(g.onclick, m.onclick, n.onclick, typeof g.click, typeof n.click, typeof m.click)"], 0],
    ["", ["const g = document.createElementNS(" + SVG + ", 'g'); document.body.appendChild(g); const log = []; g.onclick = () => log.push('svg handler'); g.addEventListener('click', (e) => log.push('listener ' + e.eventPhase)); document.body.addEventListener('click', (e) => log.push('body ' + (e.target === g))); const e = document.createEvent('Event'); e.initEvent('click', true, true); g.dispatchEvent(e); console.log(log.join(' | '))"], 0],
    ["<svg id=s viewBox='0 0 1 1'><foreignObject><div id=d></div></foreignObject><clipPath></clipPath></svg><math id=m><mi>x</mi></math>", [show + "for (const id of ['s', 'd', 'm']) console.log(show(document.getElementById(id))); const s = document.getElementById('s'); console.log(show(s.lastChild), show(document.getElementById('m').firstChild), s.getAttribute('viewBox'), s.getAttribute('viewbox'))"], 0],
    ["<p id=p>x</p>", ["const p = document.getElementById('p'); console.log(p.namespaceURI, p.prefix, p.localName, document.body.localName, document.documentElement.namespaceURI)"], 0],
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
