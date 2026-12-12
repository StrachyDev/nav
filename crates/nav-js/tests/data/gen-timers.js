// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/timers.tsv: timers, tasks and microtasks in a page,
// as a browser runs them. Node.js is not the reference here: its timers
// are objects and wait at least 1 ms. Run this file's text in the console
// of a page of a Chromium-based browser (an `about:blank` tab will do); it
// evaluates to the table. Each case runs in an iframe of its own, whose
// `<script>` elements run one after the other, each followed by its
// microtasks, then waits `wait` milliseconds while its timers run.
// Columns: the scripts as a JSON array, the wait, and what the page logged
// and the errors it reported, one per line.
(async () => {
  const cases = [
    [["setTimeout(() => console.log('a'), 10); setTimeout(() => console.log('b'), 5); console.log('sync')"], 40],
    [["setTimeout(() => console.log(1), 0); setTimeout(() => console.log(2), 0); setTimeout(() => console.log(3), 0)"], 30],
    [["setTimeout(() => console.log('timeout'), 0); Promise.resolve().then(() => console.log('micro'))"], 30],
    [["setTimeout(() => { console.log('outer'); setTimeout(() => console.log('inner'), 0); Promise.resolve().then(() => console.log('outer micro')); }, 0); setTimeout(() => console.log('second'), 0)"], 30],
    [["const a = setTimeout(() => {}, 0); const b = setTimeout(() => {}, 0); console.log(typeof a, b - a, a > 0, Number.isInteger(a))"], 20],
    [["const t = setTimeout(() => console.log('never'), 5); clearTimeout(t); setTimeout(() => console.log('kept'), 10)"], 40],
    [["let n = 0; const i = setInterval(() => { n++; console.log('tick', n); if (n === 3) clearInterval(i); }, 10)"], 100],
    [["let n = 0; const i = setInterval(() => { n++; console.log('tick', n); if (n === 2) clearTimeout(i); }, 10)"], 80],
    [["const t = setTimeout(() => console.log('never'), 10); clearInterval(t); console.log('cleared')"], 40],
    [["setTimeout((a, b) => console.log(a, b), 0, 'x', 'y')"], 20],
    [["setTimeout((...rest) => console.log(rest.length, rest.join()), 0, 1, 2, 3)"], 20],
    [["setTimeout(() => console.log('late'), '20'); setTimeout(() => console.log('early'), 10)"], 60],
    [["setTimeout(() => console.log('b'), 5); setTimeout(() => console.log('a'), -10); setTimeout(() => console.log('nan'), NaN)"], 40],
    [["setTimeout(() => console.log('first'), 10.9); setTimeout(() => console.log('second'), 10)"], 50],
    [["setTimeout(() => console.log('wrapped'), 4294967296 + 5); setTimeout(() => console.log('plain'), 15)"], 60],
    [["setTimeout(() => console.log('obj'), {valueOf() { return 10; }}); setTimeout(() => console.log('five'), 5)"], 50],
    [["setTimeout(() => { throw new Error('in timer'); }, 0); setTimeout(() => console.log('after'), 5)"], 40],
    [["setTimeout(() => { throw 'plain'; }, 0); setTimeout(() => console.log('after'), 5)"], 40],
    [["let log = []; setTimeout(() => console.log(log.join()), 10);", "log.push('second script');"], 50],
    [["const delay = (ms) => new Promise((r) => setTimeout(r, ms)); (async () => { console.log('start'); await delay(10); console.log('after 10'); await delay(5); console.log('after 15'); })()"], 80],
    [["const t2 = setTimeout(() => console.log('t2'), 20); setTimeout(() => { clearTimeout(t2); console.log('t1 cleared t2'); }, 5)"], 60],
    [["setTimeout(() => { queueMicrotask(() => console.log('micro in t1')); console.log('t1'); }, 5); setTimeout(() => console.log('t2'), 5)"], 40],
    [["const order = []; for (let i = 0; i < 60; i++) setTimeout(() => order.push(i), (i * 7) % 11); setTimeout(() => console.log(order.join()), 40)"], 120],
    [["let n = 0; const i = setInterval((x) => { n++; if (n === 2) { clearInterval(i); console.log(x, n); } }, 10, 'arg')"], 80],
    [["setTimeout(() => console.log('still runs'), 0); throw new Error('script failed');"], 30],
    [["Promise.resolve().then(() => setTimeout(() => console.log('from micro'), 0)); setTimeout(() => console.log('from script'), 0)"], 30],
    [["clearTimeout(); clearTimeout(undefined); clearTimeout('abc'); clearTimeout(-1); clearInterval(1e10); console.log('no-ops')"], 20],
    [["const a = setTimeout(() => {}, 0); const b = setInterval(() => {}, 1000); clearInterval(b); const c = setTimeout(() => {}, 0); console.log(b - a, c - b)"], 20],
    [["setTimeout(() => console.log('one'), 0);", "setTimeout(() => console.log('two'), 0);", "console.log('three')"], 30],
    [["let count = 0; function again() { count++; if (count < 5) setTimeout(again, 0); else console.log('count', count); } setTimeout(again, 0)"], 60],
    [["let ids = []; for (let i = 0; i < 3; i++) ids.push(setTimeout(() => console.log('t', i), 10 - i * 3)); clearTimeout(ids[1])"], 40],
    [["const i = setInterval(() => { console.log('once'); clearInterval(i); }, 0); setTimeout(() => console.log('later'), 20)"], 50],
    [["const p = new Promise((resolve) => setTimeout(() => resolve('done'), 10)); p.then((v) => console.log(v)); console.log('waiting')"], 50],
    [["let resolveLater; const p = new Promise((r) => { resolveLater = r; }); setTimeout(() => { console.log('resolving'); resolveLater(1); console.log('resolved'); }, 5); p.then(() => console.log('then'))"], 40],
    // Timers nested more than 5 deep wait at least 4 ms.
    [["let n = 0; const i = setInterval(() => n++, 0); setTimeout(() => { console.log('interval runs before 3ms:', n); clearInterval(i); }, 3);"], 50],
    [["let depth = 0; function nest() { depth++; if (depth < 12) setTimeout(nest, 0); } setTimeout(nest, 0); setTimeout(() => console.log('nested depth at 3ms:', depth), 3);"], 50],
  ];
  const run = ([scripts, wait], index) => new Promise((resolve) => {
    const lines = [];
    const key = "__timers" + index;
    window[key] = (line) => lines.push(line);
    const prelude = "console.log = (...a) => parent." + key + "('log\\t' + a.join(' '));"
      + "addEventListener('error', (e) => parent." + key + "('error\\t' + (e.error !== null && typeof e.error === 'object' && 'name' in e.error ? Error.prototype.toString.call(e.error) : String(e.error))));";
    const tag = (source) => "<scr" + "ipt>" + source.replace(/<\/script/gi, "<\\/script") + "</scr" + "ipt>";
    const frame = document.createElement("iframe");
    frame.srcdoc = tag(prelude) + scripts.map(tag).join("");
    document.body.appendChild(frame);
    setTimeout(() => {
      frame.remove();
      delete window[key];
      resolve(JSON.stringify(scripts) + "\t" + wait + "\t" + JSON.stringify(lines.join("\n")));
    }, wait + 300);
  });
  const rows = [];
  // A few at a time, so that a busy page does not delay timers much.
  for (let start = 0; start < cases.length; start += 4) {
    rows.push(...await Promise.all(cases.slice(start, start + 4).map((c, i) => run(c, start + i))));
  }
  return rows.join("\n") + "\n";
})()
