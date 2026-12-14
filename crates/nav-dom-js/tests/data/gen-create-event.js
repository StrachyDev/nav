// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/create-event.tsv: `document.createEvent`,
// `initEvent` and `dispatchEvent`, run by a browser, Chromium, with the
// harness of tests/data/gen-dom.js: run this file's text in the console of
// a page served over HTTP. What Nav refuses (the interfaces it does not
// have, the `DOMException`s) is not here: see the refusals in
// tests/dom.rs and docs/compilation.md (M6ad).
(async () => {
  const tree = "<div id=outer><p id=mid><span id=s>x</span></p></div>";
  const state = "const state = (e) => [JSON.stringify(e.type), e.bubbles, e.cancelable, e.composed, e.isTrusted, e.eventPhase, e.target, e.currentTarget, e.defaultPrevented, typeof e.timeStamp].join(' ');";
  const cases = [
    ["", [state + "for (const n of ['Event', 'event', 'EVENTS', 'Events', 'HTMLEvents', 'htmlevents', 'SVGEvents', 'svgevents']) console.log(n, state(document.createEvent(n)))"], 0],
    ["", [state + "for (const n of ['MouseEvent', 'MouseEvents', 'mouseevents']) console.log(n, state(document.createEvent(n)))"], 0],
    ["", ["const a = document.createEvent('Event'); const b = document.createEvent('Event'); console.log(a === b, typeof a, a.timeStamp <= performance.now(), a.timeStamp >= 0)"], 0],
    ["", ["try { document.createEvent(); } catch (e) { console.log(e.name, e.message); }"], 0],
    ["", [state + "const e = document.createEvent('Event'); e.initEvent('x'); console.log(state(e)); e.initEvent('y', true); console.log(state(e)); e.initEvent('z', 1, 'yes'); console.log(state(e)); e.initEvent(5, 0, ''); console.log(state(e)); e.initEvent(null, undefined, null); console.log(state(e))"], 0],
    ["", ["const e = document.createEvent('Event'); try { e.initEvent(); } catch (x) { console.log(x.name, x.message); } console.log(JSON.stringify(e.type))"], 0],
    [tree, ["const e = document.createEvent('Event'); e.initEvent('ping', true, true); const s = document.getElementById('s'); const log = []; s.addEventListener('ping', function (ev) { log.push('s ' + (ev === e) + ' ' + ev.eventPhase + ' ' + (this === s) + ' ' + ev.isTrusted + ' ' + ev.mark); }); document.getElementById('outer').addEventListener('ping', (ev) => log.push('outer ' + ev.eventPhase + ' ' + (ev.target === s) + ' ' + (ev.currentTarget.id))); document.getElementById('outer').addEventListener('ping', () => log.push('outer capture'), true); document.addEventListener('ping', () => log.push('document')); window.addEventListener('ping', (ev) => log.push('window ' + (ev.currentTarget === window))); e.mark = 'm'; const r = s.dispatchEvent(e); console.log(log.join(' | '), r, e.eventPhase, e.currentTarget, e.target === s, e.mark)"], 0],
    [tree, ["const e = document.createEvent('Event'); e.initEvent('ping', false, false); const s = document.getElementById('s'); const log = []; s.addEventListener('ping', (ev) => log.push('s ' + ev.eventPhase)); document.getElementById('mid').addEventListener('ping', () => log.push('mid bubble')); document.getElementById('mid').addEventListener('ping', () => log.push('mid capture'), true); console.log(s.dispatchEvent(e), log.join(' | '))"], 0],
    [tree, ["const s = document.getElementById('s'); s.addEventListener('ping', (ev) => ev.preventDefault()); const e = document.createEvent('Event'); e.initEvent('ping', true, true); console.log(s.dispatchEvent(e), e.defaultPrevented); const f = document.createEvent('Event'); f.initEvent('ping', true, false); console.log(s.dispatchEvent(f), f.defaultPrevented)"], 0],
    [tree, ["const s = document.getElementById('s'); s.addEventListener('ping', (ev) => ev.preventDefault(), {passive: true}); const e = document.createEvent('Event'); e.initEvent('ping', true, true); console.log(s.dispatchEvent(e), e.defaultPrevented)"], 0],
    [tree, ["const s = document.getElementById('s'); s.addEventListener('ping', (ev) => ev.preventDefault()); const e = document.createEvent('Event'); e.initEvent('ping', true, true); s.dispatchEvent(e); console.log(e.defaultPrevented, s.dispatchEvent(e), e.defaultPrevented); e.initEvent('pong', true, true); console.log(e.defaultPrevented, e.target === s, e.type)"], 0],
    [tree, ["const s = document.getElementById('s'); const log = []; s.addEventListener('ping', (ev) => { log.push('s'); ev.stopPropagation(); }); document.body.addEventListener('ping', () => log.push('body')); const e = document.createEvent('Event'); e.initEvent('ping', true, true); s.dispatchEvent(e); s.dispatchEvent(e); console.log(log.join(' | '))"], 0],
    [tree, ["const s = document.getElementById('s'); const log = []; s.addEventListener('ping', (ev) => { log.push('in ' + ev.type + ' ' + ev.bubbles); ev.initEvent('changed', false, true); log.push('after ' + ev.type + ' ' + ev.bubbles + ' ' + ev.cancelable); }); document.body.addEventListener('ping', () => log.push('body')); const e = document.createEvent('Event'); e.initEvent('ping', true, false); s.dispatchEvent(e); console.log(log.join(' | '), e.type)"], 0],
    [tree, ["const s = document.getElementById('s'); const log = []; s.addEventListener('ping', (ev) => { log.push('first'); ev.stopImmediatePropagation(); }); s.addEventListener('ping', () => log.push('second')); const e = document.createEvent('Event'); e.initEvent('ping', true, true); s.dispatchEvent(e); s.dispatchEvent(e); console.log(log.join(' | '))"], 0],
    [tree, ["const s = document.getElementById('s'); let saved; s.addEventListener('click', (ev) => { saved = ev; }); s.click(); const log = []; s.addEventListener('click', (ev) => log.push(ev.isTrusted + ' ' + (ev === saved))); console.log(saved.isTrusted); s.dispatchEvent(saved); console.log(log.join(' | '), saved.isTrusted)"], 0],
    [tree, ["const log = []; window.addEventListener('load', () => log.push('window')); document.addEventListener('load', () => log.push('document')); document.getElementById('s').addEventListener('load', () => log.push('s')); const e = document.createEvent('Event'); e.initEvent('load', true, false); document.getElementById('s').dispatchEvent(e); const f = document.createEvent('Event'); f.initEvent('ping', true, false); window.addEventListener('ping', (ev) => log.push('ping ' + (ev.target === window) + ' ' + ev.eventPhase)); window.dispatchEvent(f); console.log(log.join(' | '))"], 0],
    [tree, ["const log = []; const e = document.createEvent('Event'); e.initEvent('ping', true, false); document.addEventListener('ping', (ev) => log.push('document ' + ev.eventPhase + ' ' + (ev.target === document))); window.addEventListener('ping', () => log.push('window')); console.log(document.dispatchEvent(e), log.join(' | '))"], 0],
    [tree, ["const p = document.createElement('p'); const log = []; p.addEventListener('ping', (ev) => log.push('detached ' + ev.eventPhase)); document.body.addEventListener('ping', () => log.push('body')); const e = document.createEvent('HTMLEvents'); e.initEvent('ping', true, true); console.log(p.dispatchEvent(e), log.join(' | '))"], 0],
    [tree, ["const s = document.getElementById('s'); s.addEventListener('ping', () => { throw new Error('listener failed'); }); s.addEventListener('ping', () => console.log('next listener runs')); const e = document.createEvent('Event'); e.initEvent('ping', true, true); console.log('returned', s.dispatchEvent(e))"], 0],
    [tree, ["const s = document.getElementById('s'); s.addEventListener('ping', () => Promise.resolve().then(() => console.log('micro'))); const e = document.createEvent('Event'); e.initEvent('ping', true, true); s.dispatchEvent(e); console.log('sync after')"], 0],
    [tree, ["const s = document.getElementById('s'); const log = []; s.onping = () => log.push('not a handler'); s.onclick = (ev) => { log.push('handler ' + ev.type); return false; }; const e = document.createEvent('Event'); e.initEvent('click', true, true); console.log(s.dispatchEvent(e), e.defaultPrevented, log.join(' | '))"], 0],
    [tree, ["const s = document.getElementById('s'); try { s.dispatchEvent(); } catch (e) { console.log(e.name, e.message); } try { s.dispatchEvent({}); } catch (e) { console.log(e.name, e.message); } try { s.dispatchEvent(s); } catch (e) { console.log(e.name, e.message); } try { s.dispatchEvent(null); } catch (e) { console.log(e.name, e.message); }"], 0],
    [tree, ["const s = document.getElementById('s'); const e = document.createEvent('MouseEvents'); e.initEvent('click', true, true); const log = []; document.body.addEventListener('click', (ev) => log.push(ev === e, ev.composed, ev.isTrusted, ev.eventPhase)); console.log(s.dispatchEvent(e), log.join(' '))"], 0],
    [tree, ["const s = document.getElementById('s'); const e = document.createEvent('Event'); e.initEvent('ping', false, false); s.addEventListener('ping', (ev) => console.log('once', ev.type), {once: true}); s.dispatchEvent(e); s.dispatchEvent(e); setTimeout(() => { s.dispatchEvent(e); console.log('timer', e.type, e.target === s); }, 5)"], 20],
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
