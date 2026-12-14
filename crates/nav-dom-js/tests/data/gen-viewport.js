// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/viewport.tsv: the viewport as the window gives it to
// scripts (`innerWidth`, `innerHeight`, the scroll position, the shape of
// the [Replaceable] members) and the `resize` event, run by a browser,
// Chromium: run this file's text in the console of a page served over
// HTTP. Each case loads in a `srcdoc` frame without border whose size the
// case sets, which is the viewport of its document, so that no value
// depends on the browser's window; a case may then resize the frame, and
// the page sees its viewport change: Chromium fires `resize` at the next
// update of the rendering, which a hidden tab delays, hence the long wait
// after a resize. Each line is the size, the scripts,
// the size after the scripts ("-" for none), and what the page printed.
(async () => {
  const replaceable = "['innerWidth', 'innerHeight', 'scrollX', 'scrollY', 'pageXOffset', 'pageYOffset', 'devicePixelRatio', 'outerWidth', 'outerHeight', 'screenX', 'screenY', 'screenLeft', 'screenTop', 'screen', 'visualViewport']";
  const cases = [
    ["300x200", ["console.log(innerWidth, innerHeight, typeof innerWidth, Number.isInteger(innerHeight), window.innerWidth === innerWidth, self.innerHeight)"], "-"],
    ["517x203", ["console.log(innerWidth, innerHeight, globalThis.innerWidth, window['innerHeight'])"], "-"],
    ["300x200", ["for (const n of " + replaceable + ") { const d = Object.getOwnPropertyDescriptor(window, n); console.log(n, window.hasOwnProperty(n), Object.getPrototypeOf(window).hasOwnProperty(n), typeof d.get, d.get.name, d.get.length, typeof d.set, d.set.name, d.set.length, 'value' in d, d.enumerable, d.configurable); }"], "-"],
    ["300x200", ["console.log(scrollX, scrollY, pageXOffset, pageYOffset, 1 / scrollX, 1 / pageYOffset, typeof scrollY)"], "-"],
    ["300x200", ["document.body.innerHTML = '<div style=\"width:3000px;height:3000px\"></div>'; console.log(innerWidth, innerHeight)"], "-"],
    ["300x200", ["innerWidth = 5; console.log(innerWidth, typeof innerWidth, JSON.stringify(Object.getOwnPropertyDescriptor(window, 'innerWidth'))); innerWidth = 'a'; console.log(innerWidth, window.innerWidth, innerHeight)"], "-"],
    ["300x200", ["'use strict'; innerHeight = {}; console.log(typeof innerHeight, innerHeight === window.innerHeight); window.scrollY = 7; console.log(scrollY, pageYOffset); pageXOffset = null; console.log(pageXOffset, scrollX)"], "-"],
    ["300x200", ["innerWidth = 1; window.innerHeight = undefined;", "console.log(innerWidth, innerHeight, 'innerHeight' in window, Object.keys(window).includes('innerHeight'))"], "-"],
    ["300x200", ["console.log(delete window.innerWidth, typeof window.innerWidth, 'innerWidth' in window, window.hasOwnProperty('innerWidth'), innerHeight)"], "-"],
    ["300x200", ["innerWidth = 5; console.log(delete window.innerWidth, typeof window.innerWidth, 'innerWidth' in window)"], "-"],
    ["300x200", ["const d = Object.getOwnPropertyDescriptor(window, 'innerWidth'); try { d.get.call({}); } catch (e) { console.log(e.name, e.message); } try { d.get.call(document); } catch (e) { console.log(e.name, e.message); } console.log(d.get.call(undefined), d.get.call(null), d.get.call(window)); try { d.set.call({}, 4); } catch (e) { console.log(e.name, e.message); } d.set.call(undefined, 8); console.log(innerWidth, d.get.call(window)); d.set.call(null); console.log(typeof innerWidth, 'innerWidth' in window)"], "-"],
    ["300x200", ["(function () { 'use strict'; window.innerHeight = 4; this === undefined && console.log(innerHeight); })(); console.log(['innerWidth', 'scrollY', 'screen', 'addEventListener'].map((n) => Object.keys(window).includes(n)).join())"], "-"],
    ["300x200", ["addEventListener('resize', (e) => console.log(e.type, e.bubbles, e.cancelable, e.isTrusted, e.target === window, e.currentTarget === window, e.eventPhase, innerWidth, innerHeight)); onresize = (e) => console.log('handler', e.type, innerWidth); document.addEventListener('resize', () => console.log('document'));"], "400x250"],
    ["300x200", ["addEventListener('resize', () => console.log('resize', innerWidth, innerHeight));"], "300x260"],
    ["300x200", ["innerWidth = 5; addEventListener('resize', () => console.log('resize', innerWidth, innerHeight, scrollY));"], "350x200"],
    ["300x200", ["addEventListener('resize', (e) => { console.log('first', innerWidth); Promise.resolve().then(() => console.log('micro')); }); addEventListener('resize', () => console.log('second'));"], "200x100"],
  ];
  const size = (frame, text) => {
    const [width, height] = text.split("x");
    frame.style.width = width + "px";
    frame.style.height = height + "px";
  };
  const run = ([dimensions, scripts, resize], index) => new Promise((resolve) => {
    const lines = [];
    const key = "__viewport" + index;
    window[key] = (line) => lines.push(line);
    const prelude = "console.log = (...a) => parent." + key + "('log\\t' + a.map(String).join(' '));"
      + "addEventListener('error', (e) => parent." + key + "('error\\t' + (e.error !== null && typeof e.error === 'object' && 'name' in e.error ? Error.prototype.toString.call(e.error) : String(e.error))));";
    const tag = (source) => "<scr" + "ipt>" + source.replace(/<\/script/gi, "<\\/script") + "</scr" + "ipt>";
    const frame = document.createElement("iframe");
    frame.style.border = "0";
    frame.style.display = "block";
    size(frame, dimensions);
    frame.srcdoc = "<!doctype html><html><head>" + tag(prelude) + "</head><body>" + scripts.map(tag).join("") + "</body></html>";
    frame.onload = () => {
      if (resize !== "-") size(frame, resize);
      setTimeout(() => {
        frame.remove();
        delete window[key];
        resolve(dimensions + "\t" + JSON.stringify(scripts) + "\t" + resize + "\t" + JSON.stringify(lines.join("\n")));
      }, resize === "-" ? 300 : 1500);
    };
    document.body.appendChild(frame);
  });
  const rows = [];
  for (const [index, c] of cases.entries()) rows.push(await run(c, index));
  return rows.join("\n") + "\n";
})()
