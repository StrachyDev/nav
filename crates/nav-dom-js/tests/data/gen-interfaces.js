// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/interfaces.tsv: the interface objects of the
// document's classes, and what scripts see of the objects Nav makes
// (`Object.prototype.toString`, `constructor`, `instanceof`, prototypes),
// run by a browser, Chromium, with the harness of tests/data/gen-dom.js:
// run this file's text in the console of a page served over HTTP. The
// interfaces are those Nav has a class for: the DOM's, every `HTML…Element`
// and `SVG…Element` of the window, and the hidden `WindowProperties`; the
// rows compare the sorted own property names of each prototype, so that a
// member Chromium has and Nav neither provides nor refuses shows. What Nav
// refuses (constructing `Document`, `EventTarget`, the mouse events and
// subclasses, `var` over an interface, the window's other globals) is not
// here: see the refusals in tests/dom.rs and docs/compilation.md (M6af).
(async () => {
  const base = ["EventTarget", "Node", "Document", "HTMLDocument", "Element", "CharacterData", "Text", "Comment", "DocumentType", "Event", "UIEvent", "MouseEvent", "PointerEvent", "Window", "Performance", "PerformanceTiming", "MathMLElement"];
  const names = base.concat(Object.getOwnPropertyNames(window).filter((n) => /^(HTML|SVG)\w*Element$/.test(n)).sort());
  const constructors = ["EventTarget", "Document", "Text", "Comment", "Event", "UIEvent", "MouseEvent", "PointerEvent"];
  // One line per interface: its object, its prototype, and what calling
  // and constructing it throw.
  const probe = "const flags = (d) => d === undefined ? 'none' : ('value' in d ? 'data' : 'accessor') + (d.writable ? ' w' : '') + (d.enumerable ? ' e' : '') + (d.configurable ? ' c' : '');"
    + "const thrown = (f) => { try { f(); return 'returned'; } catch (e) { return e.name + ': ' + e.message; } };"
    + "const probe = (n, constructs) => { const I = window[n]; const P = I.prototype; const parent = Object.getPrototypeOf(I) === Function.prototype ? '(Function.prototype)' : Object.getPrototypeOf(I).name;"
    + " const pp = Object.getPrototypeOf(P); const above = pp === Object.prototype ? '(Object.prototype)' : Object.prototype.toString.call(pp);"
    + " const statics = Object.getOwnPropertyNames(I).sort().map((k) => { const d = Object.getOwnPropertyDescriptor(I, k); return typeof d.value === 'number' ? k + '=' + d.value + ' ' + flags(d) : k; });"
    + " const constants = Object.getOwnPropertyNames(P).filter((k) => /^[A-Z][A-Z_0-9]+$/.test(k) && typeof Object.getOwnPropertyDescriptor(P, k).value === 'number').sort().map((k) => k + '=' + Object.getOwnPropertyDescriptor(P, k).value + ' ' + flags(Object.getOwnPropertyDescriptor(P, k)));"
    + " return [n, typeof I, I.name, I.length, flags(Object.getOwnPropertyDescriptor(window, n)), flags(Object.getOwnPropertyDescriptor(I, 'prototype')), flags(Object.getOwnPropertyDescriptor(P, 'constructor')), P.constructor === I, flags(Object.getOwnPropertyDescriptor(P, Symbol.toStringTag)), P[Symbol.toStringTag], parent, above, Object.prototype.toString.call(P), Object.getOwnPropertySymbols(I).length, Function.prototype.toString.call(I), thrown(() => I()), constructs ? '(constructs)' : thrown(() => new I()), statics.join(','), constants.join(','), Object.getOwnPropertyNames(P).filter((k) => n !== 'Window' || k === 'constructor' || /^[A-Z]/.test(k) || !(k in window)).sort().join(',')].join(' | '); };";
  const cases = [];
  for (let start = 0; start < names.length; start += 12) {
    const group = names.slice(start, start + 12);
    cases.push(["", [probe + "for (const n of " + JSON.stringify(group) + ") console.log(probe(n, " + JSON.stringify(constructors) + ".includes(n)))"], 0]);
  }
  // What the objects Nav makes say of themselves.
  const show = "const show = (label, x) => { const chain = []; for (let p = Object.getPrototypeOf(x); p !== null; p = Object.getPrototypeOf(p)) { const own = Object.prototype.hasOwnProperty.call(p, 'constructor') ? p.constructor : null; chain.push(own === null ? '(' + Object.prototype.toString.call(p) + ')' : own.name + (own.prototype === p ? '' : '?') + (x instanceof own ? '' : ' not instanceof')); }"
    + " const C = x.constructor; const plain = !Object.prototype.hasOwnProperty.call(Object.getPrototypeOf(x), 'toString'); return [label, Object.prototype.toString.call(x), plain ? String(x) : '(stringifier)', plain ? `${x}` : '', plain ? x + '' : '', C.name, C === window[C.name], Object.getPrototypeOf(x) === C.prototype, chain.join(' > ')].join(' | '); };";
  const html = "a abbr acronym address applet area article aside audio b base basefont bdi bdo bgsound big blink blockquote body br button camera canvas caption center cite code col colgroup command data datalist dd del details dfn dialog dir div dl dt element em embed fencedframe fieldset figcaption figure font footer form frame frameset geolocation h1 h2 h3 h4 h5 h6 head header hgroup hr html i iframe image img input ins isindex kbd keygen label layer legend li link listing main map mark marquee math menu menuitem meta meter microphone model multicol nav nextid nobr noembed noframes nolayer noscript object ol optgroup option output p param permission picture plaintext portal pre progress q rb rp rt rtc ruby s samp script search section select selectedcontent selectedoption slot small source spacer span strike strong style sub summary sup svg table tbody td template textarea tfoot th thead time title tr track tt u ul usermedia var video wbr xmp foo x-y a- a-b-c a-1 annotation-xml color-profile font-face font-face-src font-face-uri font-face-format font-face-name missing-glyph".split(" ");
  const svg = ["a", "animate", "animateMotion", "animateTransform", "circle", "clipPath", "defs", "desc", "discard", "ellipse", "feBlend", "feColorMatrix", "feComponentTransfer", "feComposite", "feConvolveMatrix", "feDiffuseLighting", "feDisplacementMap", "feDistantLight", "feDropShadow", "feFlood", "feFuncA", "feFuncB", "feFuncG", "feFuncR", "feGaussianBlur", "feImage", "feMerge", "feMergeNode", "feMorphology", "feOffset", "fePointLight", "feSpecularLighting", "feSpotLight", "feTile", "feTurbulence", "filter", "foreignObject", "g", "image", "line", "linearGradient", "marker", "mask", "metadata", "mpath", "path", "pattern", "polygon", "polyline", "radialGradient", "rect", "script", "set", "stop", "style", "svg", "switch", "symbol", "text", "textPath", "title", "tspan", "use", "view", "font", "hatch", "unknown", "altGlyph", "cursor", "font-face", "tref", "feblend", "lineargradient", "foreignobject", "clippath", "textpath", "SVG"];
  for (let start = 0; start < html.length; start += 40) {
    cases.push(["", [show + "for (const t of " + JSON.stringify(html.slice(start, start + 40)) + ") console.log(show(t, document.createElement(t)))"], 0]);
  }
  for (let start = 0; start < svg.length; start += 40) {
    cases.push(["", [show + "for (const t of " + JSON.stringify(svg.slice(start, start + 40)) + ") console.log(show('svg ' + t, document.createElementNS('http://www.w3.org/2000/svg', t)))"], 0]);
  }
  cases.push(
    ["<p id=p>x<!--c--></p><svg id=s><g id=g><rect id=r></rect></g></svg><math id=m><mi>x</mi></math><x-y id=c></x-y><font-face id=f></font-face><a-b.c id=d></a-b.c>", [show + "for (const [label, x] of [['window', window], ['document', document], ['doctype', document.firstChild], ['html', document.documentElement], ['head', document.head], ['body', document.body], ['p', document.getElementById('p')], ['text', document.getElementById('p').firstChild], ['comment', document.getElementById('p').lastChild], ['svg', document.getElementById('s')], ['g', document.getElementById('g')], ['rect', document.getElementById('r')], ['math', document.getElementById('m')], ['mi', document.getElementById('m').firstChild], ['x-y', document.getElementById('c')], ['font-face', document.getElementById('f')], ['a-b.c', document.getElementById('d')]]) console.log(show(label, x))"], 0],
    ["", [show + "for (const [label, x] of [['createTextNode', document.createTextNode('t')], ['createComment', document.createComment('c')], ['new Text', new Text('t')], ['new Comment', new Comment('c')], ['mathml', document.createElementNS('http://www.w3.org/1998/Math/MathML', 'mi')], ['null namespace', document.createElementNS(null, 'x')], ['other namespace', document.createElementNS('urn:x', 'svg')], ['performance', performance], ['timing', performance.timing]]) console.log(show(label, x))"], 0],
    ["", [show + "for (const n of ['Event', 'Events', 'HTMLEvents', 'SVGEvents', 'MouseEvent', 'MouseEvents']) console.log(show('createEvent ' + n, document.createEvent(n))); console.log(show('new Event', new Event('x'))); document.body.addEventListener('click', (e) => console.log(show('click', e))); document.body.click();"], 0],
    ["", [show + "for (const [label, x] of [['HTMLElement.prototype', HTMLElement.prototype], ['Node.prototype', Node.prototype], ['EventTarget.prototype', EventTarget.prototype], ['created from HTMLElement.prototype', Object.create(HTMLElement.prototype)], ['created from Event.prototype', Object.create(Event.prototype)]]) console.log(show(label, x)); const wp = Object.getPrototypeOf(Window.prototype); console.log([Object.prototype.toString.call(wp), String(wp), Object.getOwnPropertyNames(wp).join(','), Object.getPrototypeOf(wp) === EventTarget.prototype, wp.constructor === EventTarget, 'WindowProperties' in window, typeof Object.getOwnPropertyDescriptor(wp, Symbol.toStringTag)].join(' | '))"], 0],
    // Constructors.
    ["", ["const state = (e) => [JSON.stringify(e.type), e.bubbles, e.cancelable, e.composed, e.isTrusted, e.eventPhase, e.target, e.currentTarget, e.defaultPrevented, typeof e.timeStamp, e.timeStamp <= performance.now()].join(' '); const t = (f) => { try { return state(f()); } catch (x) { return x.name + ': ' + x.message; } }; console.log(t(() => new Event('x'))); console.log(t(() => new Event('x', {bubbles: 1, cancelable: 'a', composed: {}}))); console.log(t(() => new Event('x', {bubbles: 0, cancelable: '', composed: null}))); console.log(t(() => new Event('x', null))); console.log(t(() => new Event('x', undefined))); console.log(t(() => new Event('x', 5))); console.log(t(() => new Event('x', 'str'))); console.log(t(() => new Event('x', true))); console.log(t(() => new Event('x', Symbol('s')))); console.log(t(() => new Event('x', () => 0))); console.log(t(() => new Event('x', [1]))); console.log(t(() => new Event('x', document))); console.log(t(() => new Event(5))); console.log(t(() => new Event(null))); console.log(t(() => new Event(undefined))); console.log(t(() => new Event({toString() { return 'obj'; }}))); console.log(t(() => new Event(Symbol('s')))); console.log(t(() => new Event()));"], 0],
    ["", ["const log = []; const init = {get composed() { log.push('composed'); return true; }, get bubbles() { log.push('bubbles'); return true; }, get cancelable() { log.push('cancelable'); return false; }, get other() { log.push('other'); return 1; }}; const e = new Event({toString() { log.push('type'); return 'y'; }}, init); console.log(log.join(','), e.type, e.bubbles, e.cancelable, e.composed); try { new Event('x', {get bubbles() { throw new Error('boom'); }}); } catch (x) { console.log(x.message); } try { new Event({toString() { throw new Error('type first'); }}, {get bubbles() { log.push('late'); return true; }}); } catch (x) { console.log(x.message, log.length); }"], 0],
    ["<div id=d><span id=s></span></div>", ["const e = new Event('ping', {bubbles: true}); const s = document.getElementById('s'); const seen = []; s.addEventListener('ping', (ev) => seen.push(ev === e, ev.isTrusted, ev.eventPhase, ev.target === s)); document.getElementById('d').addEventListener('ping', (ev) => seen.push('d ' + ev.eventPhase)); window.addEventListener('ping', () => seen.push('window')); console.log(s.dispatchEvent(e), seen.join(' '), e.eventPhase, e.target === s, e.currentTarget); const f = new Event('pong', {cancelable: true}); s.addEventListener('pong', (ev) => ev.preventDefault()); console.log(s.dispatchEvent(f), f.defaultPrevented); const g = new Event('x'); g.initEvent('z', true, true); console.log(g.type, g.bubbles, g.cancelable, g.isTrusted); console.log(new Event('a') === new Event('a'), new Event('a') instanceof Event, Object.getPrototypeOf(new Event('a')) === Event.prototype)"], 0],
    ["<p id=p></p>", ["const show = (n) => [n.nodeName, JSON.stringify(n.data), n.parentNode, n.nodeType, Object.prototype.toString.call(n)].join(' '); console.log(show(new Text('a'))); console.log(show(new Text())); console.log(show(new Text(undefined))); console.log(show(new Text(null))); console.log(show(new Text(5))); console.log(show(new Text({toString() { return 'o'; }}))); console.log(show(new Comment('c'))); console.log(show(new Comment())); try { new Text(Symbol('s')); } catch (e) { console.log(e.name, e.message); } try { new Comment(Symbol('s')); } catch (e) { console.log(e.name, e.message); } const t = new Text('added'); document.getElementById('p').appendChild(t); console.log(t.parentNode.id, new Text('x') === new Text('x'), Text.length, Comment.length)"], 0],
    // Errors that name the receiver.
    ["<p id=p>x</p>", ["'use strict'; const t = (f) => { try { f(); return 'no error'; } catch (e) { return e.name + ': ' + e.message; } }; const p = document.getElementById('p'); for (const f of [() => { p.tagName = 1; }, () => { performance.timing.navigationStart = 1; }, () => { Object.create(p).tagName = 1; }, () => { p.firstChild.length = 1; }, () => { document.documentElement = 1; }, () => { window.document = 1; }, () => { Node.prototype = 1; }, () => { Node.ELEMENT_NODE = 5; }, () => { Node.prototype.ELEMENT_NODE = 5; }, () => { p.ELEMENT_NODE = 5; }, () => { Node.name = 'x'; }, () => { Node.length = 3; }, () => { Node.prototype.appendChild.call({}, p); }, () => { new Node.prototype.appendChild(); }, () => { new document.createElement('p'); }, () => { ({}) instanceof Node.prototype.appendChild; }]) console.log(t(f))"], 0],
    ["<p id=p>x</p>", ["const p = document.getElementById('p'); p.tagName = 1; Node.prototype = 1; Node.ELEMENT_NODE = 5; console.log(p.tagName, typeof Node.prototype, Node.ELEMENT_NODE, p.ELEMENT_NODE, document.TEXT_NODE, p.firstChild.nodeType === Node.TEXT_NODE, Event.AT_TARGET, document.createEvent('Event').BUBBLING_PHASE, Window.TEMPORARY, window.PERSISTENT)"], 0],
    // `instanceof`, the interface objects as values.
    ["<p id=p>x</p>", ["const p = document.getElementById('p'); console.log(p instanceof Node, p instanceof EventTarget, p instanceof HTMLParagraphElement, p instanceof HTMLDivElement, p instanceof SVGElement, document instanceof Document, document instanceof HTMLDocument, window instanceof Window, window instanceof EventTarget, performance instanceof EventTarget, p.firstChild instanceof CharacterData, 5 instanceof Node, ({}) instanceof Node, Object.create(Node.prototype) instanceof Node, Object.getOwnPropertySymbols(Node).length, Object.prototype.hasOwnProperty.call(Node, Symbol.hasInstance), Object.prototype.toString.call(Node), typeof Node, Node === window.Node, Node === globalThis.Node, 'Node' in window, Object.keys(window).includes('Node'), Object.getOwnPropertyNames(Node.prototype.appendChild).join(), Node.prototype.appendChild.name, String(Node.prototype.appendChild))"], 0],
    ["", ["class X extends Node {} class Y extends HTMLElement { constructor() { super(); } } console.log(typeof X, Object.getPrototypeOf(X) === Node, Object.getPrototypeOf(X.prototype) === Node.prototype, Object.getPrototypeOf(Y) === HTMLElement, String(Object.create(Y.prototype)))"], 0],
    ["", ["let Text = 1;", "console.log(Text, typeof window.Text, window.Text === Comment)"], 0],
    ["", ["window.Node = 5; console.log(typeof Node, Node, JSON.stringify(Object.getOwnPropertyDescriptor(window, 'Node')))"], 0],
    ["", ["console.log('SpeechSynthesis' in window, 'HTMLMarqueeElement' in window, 'interactionCount' in performance, 'onresourcetimingbufferfull' in performance, 'TEMPORARY' in window, Object.keys(Node).join(), Object.keys(Node.prototype).includes('ELEMENT_NODE'))"], 0],
  );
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
