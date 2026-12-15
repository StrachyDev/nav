// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/trusted-types-required.tsv: what still works in a
// page whose Content-Security-Policy requires Trusted Types
// (`require-trusted-types-for 'script'`, YouTube's), run by a browser,
// Chromium, with the harness of tests/data/gen-dom.js, the policy given by
// a `<meta>` of the head of each `srcdoc` frame: run this file's text in
// the console of a page served over HTTP. The rows hold what Nav provides
// under such a policy: policies made as without one, and the sinks given
// the trusted values they want, or strings where none is wanted. What the
// policy changes (a string, or a trusted value of the wrong kind, given to
// a sink, which asks the default policy, throws or reports a violation)
// is refused: see tests/dom.rs and docs/compilation.md (M6aj).
(async () => {
  const policy = "<meta http-equiv=\"Content-Security-Policy\" content=\"require-trusted-types-for 'script'\">";
  const t = "const t = (f) => { try { const v = f(); return v !== null && typeof v === 'object' ? Object.prototype.toString.call(v) + ' ' + JSON.stringify(String(v)) : typeof v + ' ' + (typeof v === 'string' ? JSON.stringify(v) : String(v)); } catch (e) { return e.name + ': ' + e.message; } };";
  const p = "const p = trustedTypes.createPolicy('p', {createHTML: (s) => s + '!', createScript: (s) => s + '?', createScriptURL: (s) => s + '#'});";
  const cases = [
    ["", [t + "const tt = trustedTypes; console.log(tt.defaultPolicy, t(() => tt.createPolicy('a', {}).name), t(() => tt.createPolicy('a', {}).name), t(() => tt.createPolicy('a b!', {}).name), t(() => tt.createPolicy('default', {}).name), t(() => tt.createPolicy('default', {})), tt.defaultPolicy.name, t(() => tt.createPolicy('b', 5)))"], 0],
    ["<div id=d></div>", [p + "const d = document.getElementById('d'); d.innerHTML = p.createHTML('<b>x</b>'); console.log(d.innerHTML); d.innerHTML = trustedTypes.emptyHTML; console.log(JSON.stringify(d.innerHTML)); d.innerHTML = p.createHTML('<i>y</i>'); d.textContent = 'plain <text>'; console.log(d.innerHTML); d.setAttribute('title', 'plain'); d.setAttribute('data-x', p.createScript('s')); d.setAttribute('onclick', p.createScript('go()')); d.setAttribute('ONMOUSEOVER', p.createScript('over()')); console.log(d.getAttribute('title'), d.getAttribute('data-x'), d.getAttribute('onclick'), d.getAttribute('onmouseover'))"], 0],
    ["", [p + "const s = document.createElement('script'); s.setAttribute('src', p.createScriptURL('/a.js')); s.setAttribute('type', 'text/plain'); const f = document.createElement('iframe'); f.setAttribute('srcdoc', p.createHTML('<p>in</p>')); f.setAttribute('src', 'about:blank'); const e = document.createElement('embed'); e.setAttribute('src', p.createScriptURL('/e')); const o = document.createElement('object'); o.setAttribute('data', p.createScriptURL('/o')); o.setAttribute('codebase', p.createScriptURL('/c')); o.setAttribute('type', 'x/y'); console.log(s.getAttribute('src'), s.getAttribute('type'), f.getAttribute('srcdoc'), f.getAttribute('src'), e.getAttribute('src'), o.getAttribute('data'), o.getAttribute('codebase'), o.getAttribute('type'))"], 0],
    ["<div id=d></div>", [p + "const log = []; trustedTypes.createPolicy('default', {createHTML: (s) => { log.push('html'); return s; }}); const d = document.getElementById('d'); d.innerHTML = p.createHTML('<b>direct</b>'); d.setAttribute('title', 'plain'); console.log(d.innerHTML, d.getAttribute('title'), log.length, String(trustedTypes.defaultPolicy.createHTML('called')), log.join(','))"], 0],
  ];
  const run = ([body, scripts, wait], index) => new Promise((resolve) => {
    const lines = [];
    const key = "__dom" + index;
    window[key] = (line) => lines.push(line);
    const prelude = "console.log = (...a) => parent." + key + "('log\\t' + a.map(String).join(' '));"
      + "addEventListener('error', (e) => parent." + key + "('error\\t' + (e.error !== null && typeof e.error === 'object' && 'name' in e.error ? Error.prototype.toString.call(e.error) : String(e.error))));";
    const tag = (source) => "<scr" + "ipt>" + source.replace(/<\/script/gi, "<\\/script") + "</scr" + "ipt>";
    const frame = document.createElement("iframe");
    frame.srcdoc = "<!doctype html><html><head>" + policy + tag(prelude) + "</head><body>" + body + scripts.map(tag).join("") + "</body></html>";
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
