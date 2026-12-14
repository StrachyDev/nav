// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/events.tsv: listeners and the dispatch of events,
// run by a browser, Chromium, with the harness of tests/data/gen-dom.js:
// run this file's text in the console of a page served over HTTP.
(async () => {
  const tree = "<div id=outer><p id=mid><button id=b>x</button></p></div>";
  const cases = [
    [tree, ["const log = []; const b = document.getElementById('b'); const o = document.getElementById('outer'); o.addEventListener('click', (e) => log.push('outer bubble ' + e.eventPhase + ' ' + (e.target === b) + ' ' + (e.currentTarget === o))); o.addEventListener('click', () => log.push('outer capture'), true); b.addEventListener('click', function (e) { log.push('button ' + e.eventPhase + ' ' + (this === b) + ' ' + e.type + ' ' + e.bubbles + ' ' + e.cancelable + ' ' + e.isTrusted); }); document.addEventListener('click', () => log.push('document bubble')); document.addEventListener('click', () => log.push('document capture'), {capture: true}); b.click(); console.log(log.join(' | '))"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); b.addEventListener('click', () => log.push('capture at target'), true); b.addEventListener('click', () => log.push('bubble at target')); b.addEventListener('click', () => log.push('capture at target 2'), true); b.click(); console.log(log.join(' | '))"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); const m = document.getElementById('mid'); m.addEventListener('click', (e) => { log.push('mid'); e.stopPropagation(); }); m.addEventListener('click', () => log.push('mid 2')); document.getElementById('outer').addEventListener('click', () => log.push('outer')); b.click(); console.log(log.join(' | '))"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); b.addEventListener('click', (e) => { log.push('first'); e.stopImmediatePropagation(); }); b.addEventListener('click', () => log.push('second')); document.body.addEventListener('click', () => log.push('body')); b.click(); console.log(log.join(' | '))"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); b.addEventListener('click', () => log.push('once'), {once: true}); b.click(); b.click(); console.log(log.join(' | '))"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); const f = () => log.push('f'); b.addEventListener('click', f); b.addEventListener('click', f); b.click(); b.removeEventListener('click', f); b.click(); console.log(log.join(' | '))"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); const f = () => log.push('f'); b.addEventListener('click', f, true); b.removeEventListener('click', f); b.click(); b.removeEventListener('click', f, {capture: true}); b.click(); console.log(log.join(' | '))"], 0],
    [tree, ["const b = document.getElementById('b'); let saved; b.addEventListener('click', (e) => { e.preventDefault(); saved = e; console.log('in', e.defaultPrevented, e.eventPhase, e.currentTarget === b); }); b.click(); console.log('after', saved.defaultPrevented, saved.eventPhase, saved.currentTarget, saved.target === b, saved.type)"], 0],
    [tree, ["const b = document.getElementById('b'); b.addEventListener('click', (e) => { e.preventDefault(); console.log('passive', e.defaultPrevented); }, {passive: true}); b.click()"], 0],
    [tree, ["const b = document.getElementById('b'); b.addEventListener('click', () => { throw new Error('listener failed'); }); b.addEventListener('click', () => console.log('next listener runs')); b.click(); console.log('after click')"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); b.addEventListener('click', () => { log.push('first'); b.addEventListener('click', () => log.push('added during')); }); b.click(); log.push('--'); b.click(); console.log(log.join(' | '))"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); const second = () => log.push('second'); b.addEventListener('click', () => { log.push('first'); b.removeEventListener('click', second); }); b.addEventListener('click', second); b.click(); console.log(log.join(' | '))"], 0],
    [tree, ["let count = 0; const b = document.getElementById('b'); b.addEventListener('click', () => { count++; Promise.resolve().then(() => console.log('micro after listener', count)); }); b.addEventListener('click', () => console.log('second listener', count)); b.click(); console.log('sync after click', count)"], 0],
    [tree, ["const b = document.getElementById('b'); b.addEventListener('click', (e) => console.log(typeof e.timeStamp, e.timeStamp >= 0, e.composed, typeof e.preventDefault)); b.click()"], 0],
    [tree, ["const b = document.getElementById('b'); b.addEventListener('click', null); b.addEventListener('click', undefined); b.click(); console.log('ok')"], 0],
    [tree, ["const b = document.getElementById('b'); try { b.addEventListener('click'); } catch (e) { console.log(e.message); } try { b.addEventListener(); } catch (e) { console.log(e.message); }"], 0],
    [tree, ["const p = document.createElement('p'); const log = []; p.addEventListener('click', (e) => log.push('detached ' + e.eventPhase)); document.body.addEventListener('click', () => log.push('body')); p.click(); console.log(log.join(' | '))"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); b.addEventListener('focus', () => log.push('focus')); b.addEventListener('CLICK', () => log.push('upper')); b.click(); console.log(log.length)"], 0],
    [tree, ["const b = document.getElementById('b'); b.addEventListener('click', () => { document.getElementById('mid').textContent = 'replaced'; }); document.getElementById('outer').addEventListener('click', (e) => console.log('outer still', e.target.tagName)); b.click()"], 0],
    [tree, ["let n = 0; const b = document.getElementById('b'); b.addEventListener('click', () => { n++; if (n < 3) b.click(); }); b.click(); console.log(n)"], 0],
    [tree, ["const b = document.getElementById('b'); b.addEventListener('click', () => { document.getElementById('mid').appendChild(document.createElement('i')); }); setTimeout(() => b.click(), 5); setTimeout(() => console.log(document.getElementById('mid').childElementCount), 20)"], 40],
    // Event handlers: `onclick` and its siblings.
    [tree, ["const log = []; const b = document.getElementById('b'); b.onclick = () => log.push('h'); b.addEventListener('click', () => log.push('l')); b.click(); console.log(log.join(' | '), typeof b.onclick, b.onclick === b.onclick)"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); b.addEventListener('click', () => log.push('a')); b.onclick = () => log.push('h1'); b.addEventListener('click', () => log.push('c')); b.onclick = () => log.push('h2'); b.click(); console.log(log.join(' | '))"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); b.onclick = () => log.push('h1'); b.addEventListener('click', () => log.push('c')); b.onclick = null; b.onclick = () => log.push('h2'); b.click(); console.log(log.join(' | '))"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); b.onclick = () => false; b.addEventListener('click', (e) => log.push(e.defaultPrevented)); b.click(); b.onclick = () => 0; b.click(); b.onclick = () => undefined; b.click(); b.onclick = () => true; b.click(); console.log(log.join(' | '))"], 0],
    [tree, ["console.log(document.getElementById('b').onclick, document.onclick, window.onload, window.onerror, document.body.onclick, window.onunhandledrejection, document.onreadystatechange, document.getElementById('b').onfullscreenchange)"], 0],
    [tree, ["const b = document.getElementById('b'); b.onclick = 'x'; const s = b.onclick; b.onclick = 5; const n = b.onclick; b.onclick = () => 1; b.onclick = undefined; console.log(s, n, b.onclick)"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); const f = () => log.push('f'); b.onclick = f; b.removeEventListener('click', f); b.addEventListener('click', f); b.click(); console.log(log.join(' | '), b.onclick === f)"], 0],
    [tree, ["const b = document.getElementById('b'); b.onclick = function (e) { console.log(this === b, e.currentTarget === b, e.type, arguments.length); }; b.click()"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); window.onclick = () => log.push('win'); document.onclick = () => log.push('doc'); document.body.onclick = () => log.push('body'); b.click(); console.log(log.join(' | '))"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); b.addEventListener('click', () => { document.body.onclick = () => log.push('new'); }); document.body.onclick = () => log.push('old'); b.click(); console.log(log.join(' | '))"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); b.addEventListener('click', () => { document.body.onclick = null; }); document.body.onclick = () => log.push('body'); b.click(); console.log(log.length)"], 0],
    [tree, ["const b = document.getElementById('b'); b.onclick = () => { throw new Error('handler failed'); }; b.addEventListener('click', () => console.log('next runs')); b.click(); console.log('after')"], 0],
    [tree, ["const log = []; const b = document.getElementById('b'); b.onmouseover = () => log.push('x'); b.onclick = () => log.push('c'); b.click(); console.log(log.join(' | '), typeof b.onmouseover)"], 0],
    [tree, ["const log = []; const m = document.getElementById('mid'); m.onclick = (e) => { log.push('mid ' + e.eventPhase); return false; }; document.getElementById('b').click(); console.log(log.join(' | '))"], 0],
    [tree, ["window.onerror = function () { return true; }; console.log(typeof window.onerror, typeof onerror, onerror === window.onerror)"], 0],
    [tree, ["onclick = () => console.log('global handler'); document.getElementById('b').click()"], 0],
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
