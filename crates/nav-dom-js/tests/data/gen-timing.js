// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/timing.tsv: the shape of `performance.timing`, the
// legacy `PerformanceTiming`, run by a browser, Chromium, with the harness
// of tests/data/gen-dom.js: run this file's text in the console of a page
// served over HTTP. Its values are wall-clock times, which no table pins:
// these cases read only what does not depend on the clock, and which
// attributes are still 0 while a script runs during parsing. The harness
// loads each case in a `srcdoc` frame, whose fetch Chromium times unlike
// an HTTP load's (its `fetchStart` comes before its `navigationStart`):
// the relations of an HTTP load are checked in tests/dom.rs, on the
// realm's clock, at each moment of the page's life.
(async () => {
  const provided = "['navigationStart', 'unloadEventStart', 'unloadEventEnd', 'fetchStart', 'domainLookupStart', 'domainLookupEnd', 'connectStart', 'connectEnd', 'requestStart', 'responseStart', 'responseEnd', 'domLoading', 'domInteractive', 'domContentLoadedEventStart', 'domContentLoadedEventEnd', 'domComplete', 'loadEventStart', 'loadEventEnd']";
  const all = "['navigationStart', 'unloadEventStart', 'unloadEventEnd', 'redirectStart', 'redirectEnd', 'fetchStart', 'domainLookupStart', 'domainLookupEnd', 'connectStart', 'connectEnd', 'secureConnectionStart', 'requestStart', 'responseStart', 'responseEnd', 'domLoading', 'domInteractive', 'domContentLoadedEventStart', 'domContentLoadedEventEnd', 'domComplete', 'loadEventStart', 'loadEventEnd']";
  const cases = [
    ["", ["const keys = []; for (const k in performance.timing) keys.push(k); console.log(keys.join(' '))"], 0],
    ["", ["const t = performance.timing; console.log(JSON.stringify(Object.getOwnPropertyNames(t)), JSON.stringify(Object.keys(t)), Object.getOwnPropertySymbols(t).length)"], 0],
    ["", ["const p = Object.getPrototypeOf(performance.timing); for (const n of " + all + ") { const d = Object.getOwnPropertyDescriptor(p, n); console.log(n, typeof d.get, d.get.name, d.get.length, d.set, 'value' in d, d.enumerable, d.configurable); }"], 0],
    ["", ["const t = performance.timing; console.log(" + provided + ".map((n) => n + ' ' + typeof t[n] + ' ' + Number.isInteger(t[n])).join(', '))"], 0],
    ["", ["const t = performance.timing; console.log(t === performance.timing, window.performance.timing === t, Object.getPrototypeOf(Object.getPrototypeOf(t)) === Object.prototype, typeof t, 'timing' in performance, performance.hasOwnProperty('timing'), 'navigationStart' in t, t.hasOwnProperty('navigationStart'))"], 0],
    ["", ["const d = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(performance), 'timing'); console.log(typeof d.get, d.get.name, d.get.length, d.set, d.enumerable, d.configurable)"], 0],
    ["", ["const t = performance.timing; const before = t.navigationStart; t.navigationStart = 5; t.domInteractive = 7; console.log(t.navigationStart === before, t.domInteractive, t.hasOwnProperty('navigationStart'), Object.keys(t).length)"], 0],
    ["", ["const t = performance.timing; t.custom = 5; console.log(t.custom, Object.keys(t).join(), performance.timing.custom)", "console.log(performance.timing.custom)"], 0],
    ["", ["const get = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(performance.timing), 'navigationStart').get; try { get.call({}); } catch (e) { console.log(e.name, e.message); } try { get.call(performance); } catch (e) { console.log(e.name, e.message); } try { Object.getPrototypeOf(performance.timing).domComplete; } catch (e) { console.log(e.name, e.message); }"], 0],
    ["", ["const get = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(performance), 'timing').get; try { get.call({}); } catch (e) { console.log(e.name, e.message); } console.log(get.call(performance) === performance.timing)"], 0],
    ["", ["const t = performance.timing; console.log(t.unloadEventStart, t.unloadEventEnd, t.domInteractive, t.domContentLoadedEventStart, t.domContentLoadedEventEnd, t.domComplete, t.loadEventStart, t.loadEventEnd)"], 0],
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
