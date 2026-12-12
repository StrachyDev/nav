// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/dom.tsv: scripts that read and change a document,
// run by a browser, Chromium. Run this file's text in the console of a page
// served over HTTP; it evaluates to the table. Each case is a body, scripts
// run one after the other at its end, and a wait for their timers; the page
// then removes the script elements and reads the body's HTML. Columns: the
// body, the scripts as a JSON array, the wait, then what was logged, the
// errors reported, and the final body, one per line.
(async () => {
  const cases = [
    ["<p id=a>Hi</p>", ["const p = document.getElementById('a'); console.log(p.tagName, p.textContent, p.id, p.nodeType, p.nodeName)"], 0],
    ["<div id=a><b>x</b>y</div>", ["document.getElementById('a').textContent = 'plain'"], 0],
    ["<ul id=list></ul>", ["const list = document.getElementById('list'); for (const t of ['a', 'b']) { const li = document.createElement('LI'); li.textContent = t; li.setAttribute('data-x', t); list.appendChild(li); } console.log(list.childElementCount, list.innerHTML)"], 0],
    ["<div id=a><span id=s1>1</span><span id=s2>2</span></div>", ["const a = document.getElementById('a'); const s2 = document.getElementById('s2'); a.insertBefore(s2, a.firstChild); a.removeChild(document.getElementById('s1')); console.log(a.innerHTML)"], 0],
    ["<div class=x><p class=y><em>e</em></p></div>", ["const em = document.querySelector('.x em'); console.log(em.tagName, em.closest('.x').className, em.matches('p em'), em.matches('div > em'), document.querySelector('.missing'))"], 0],
    ["<input id=i value=v>", ["const i = document.getElementById('i'); console.log(i.getAttribute('VALUE'), i.hasAttribute('value'), i.getAttribute('nope')); i.removeAttribute('value'); i.setAttribute('Type', 'text'); console.log(i.hasAttribute('value'), i.getAttribute('type'))"], 0],
    ["<div id=p><a></a>text<b></b><!--c--></div>", ["const p = document.getElementById('p'); const a = p.firstChild; console.log(a.nextSibling.nodeType, a.nextSibling.textContent, a.nextElementSibling.tagName, p.lastChild.nodeType, p.lastChild.data, p.lastElementChild.tagName, a.parentNode === p, a.parentElement === p, p.parentNode === document.body, a.previousSibling, a.previousElementSibling)"], 0],
    ["<p>x</p>", ["console.log(document.nodeType, document.nodeName, document.documentElement.tagName, document.head.tagName, document.body.tagName, JSON.stringify(document.title), document.parentNode, document.documentElement.parentNode === document)"], 0],
    ["<p id=a></p>", ["console.log(document.body === document.body, document.getElementById('a') === document.querySelector('#a'), document.getElementById('a') === document.getElementById('a'))"], 0],
    ["<p id=a></p>", ["document.getElementById('a').custom = 5;", "console.log(document.querySelector('#a').custom)"], 0],
    ["<p></p>", ["try { document.body.appendChild({}); } catch (e) { console.log(e instanceof TypeError, e.message); }"], 0],
    ["<p></p>", ["try { document.body.appendChild(); } catch (e) { console.log(e.message); }", "try { document.body.insertBefore(document.createElement('i')); } catch (e) { console.log(e.message); }", "try { document.getElementById(); } catch (e) { console.log(e.message); }"], 0],
    ["<p></p>", ["try { document.createElement.call(document.body, 'p'); } catch (e) { console.log(e.message); }"], 0],
    ["<div id=c><p>a<b>b</b></p>c</div>", ["console.log(document.textContent, document.getElementById('c').textContent)"], 0],
    ["<p id=p>héllo😀</p>", ["const t = document.getElementById('p').firstChild; console.log(t.data, t.length, t.nodeName, t.nodeType); t.data = 'new'; console.log(t.data); t.data = null; console.log(JSON.stringify(t.data))"], 0],
    ["<div id=c></div>", ["const c = document.getElementById('c'); c.appendChild(document.createComment('note')); c.appendChild(document.createTextNode('<b>&</b>')); console.log(c.innerHTML, c.lastChild.nodeName, c.firstChild.nodeName)"], 0],
    ["<div></div>", ["const d = document.querySelector('div'); d.id = 'x'; d.className = 'a b'; console.log(d.id, d.className, d.getAttribute('class'), document.querySelector('.b') === d)"], 0],
    ["<p></p>", ["console.log(document.contains(document.body), document.body.contains(document.documentElement), document.body.contains(null), document.body.contains(document.body))"], 0],
    ["<p id=p>x</p>", ["const p = document.getElementById('p'); p.textContent = 42; console.log(p.innerHTML); p.textContent = null; console.log(JSON.stringify(p.innerHTML), p.firstChild, p.hasChildNodes())"], 0],
    ["<div id=a><i>1</i></div><div id=b></div>", ["document.getElementById('b').appendChild(document.querySelector('i')); console.log(document.getElementById('a').childElementCount)"], 0],
    ["<div id=a><i>1</i></div>", ["const a = document.getElementById('a'); const b = document.createElement('b'); a.insertBefore(b, null); a.insertBefore(document.createElement('u'), b); console.log(a.innerHTML)"], 0],
    ["<p id=p>0</p>", ["let n = 0; const p = document.getElementById('p'); const t = setInterval(() => { p.textContent = ++n; if (n === 3) clearInterval(t); }, 5);"], 60],
    ["<div id=c><p>a &amp; b &lt; c&nbsp;d</p><br><img alt='x\"y'></div>", ["console.log(document.getElementById('c').innerHTML)"], 0],
    ["<svg id=s><circle></circle></svg>", ["const s = document.getElementById('s'); console.log(s.tagName, s.firstChild.tagName, s.nodeName, s.firstChild.nodeName)"], 0],
    ["<p id=x>1</p><p id=x>2</p>", ["console.log(document.getElementById('x').textContent, document.querySelector('#x').textContent)"], 0],
    ["<div id=e></div>", ["const e = document.getElementById('e'); console.log(e.childElementCount, e.firstElementChild, e.lastElementChild, e.firstChild, e.hasChildNodes(), JSON.stringify(e.textContent))"], 0],
    ["<ol><li>1</li><li>2</li><li>3</li></ol>", ["const items = []; let li = document.querySelector('li'); while (li) { items.push(li.textContent); li = li.nextElementSibling; } console.log(items.join()); console.log(document.querySelector('li:last-child').textContent, document.querySelector('li:nth-child(2)').textContent, document.querySelector('ol > li:first-child + li').textContent)"], 0],
    ["<div id=root></div>", ["function render(state) { const root = document.getElementById('root'); root.textContent = ''; for (const item of state.items) { const div = document.createElement('div'); div.className = item.done ? 'done' : 'todo'; div.textContent = item.text; root.appendChild(div); } }", "const state = {items: [{text: 'one', done: true}, {text: 'two', done: false}]}; render(state);", "setTimeout(() => { state.items.push({text: 'three', done: false}); render(state); }, 10);"], 40],
    ["<p id=p></p>", ["const p = document.getElementById('p'); p.setAttribute('title', 'a\"b<c>&'); p.setAttribute('data-n', 5); console.log(p.getAttribute('data-n'), typeof p.getAttribute('data-n'))"], 0],
    ["<div id=a></div>", ["const a = document.getElementById('a'); const text = document.createTextNode('t'); a.appendChild(text); console.log(text.parentNode === a, text.parentElement === a, a.textContent); a.removeChild(text); console.log(text.parentNode, a.hasChildNodes())"], 0],
    ["<div id=a></div>", ["Promise.resolve().then(() => { document.getElementById('a').textContent = 'micro'; }); document.getElementById('a').textContent = 'sync'; console.log(document.getElementById('a').textContent)"], 0],
    ["<p id=a class='one two'>x</p>", ["const a = document.getElementById('a'); console.log(a.matches('.one.two'), a.matches('p#a'), a.matches('div, p'), a.closest('body') === document.body, a.closest('html') === document.documentElement, a.closest('div'))"], 0],
    ["<div id=a>x</div>", ["const a = document.getElementById('a'); const keys = []; for (const k of ['appendChild', 'textContent', 'tagName', 'getAttribute']) keys.push(k in a); console.log(keys.join(), typeof a.appendChild, a.appendChild.name, a.appendChild.length)"], 0],
    // Setting innerHTML: the fragment parsing algorithm with the element as context.
    ["<div id=a>old</div>", ["const a = document.getElementById('a'); a.innerHTML = '<b>bold</b> &amp; <i>it</i><!--c-->'; console.log(a.childElementCount, a.firstChild.tagName, a.textContent, a.innerHTML)"], 0],
    ["<table><tbody id=t></tbody></table>", ["const t = document.getElementById('t'); t.innerHTML = '<tr><td>1</td></tr>'; console.log(t.innerHTML, t.firstChild.tagName)"], 0],
    ["<div id=a></div>", ["const a = document.getElementById('a'); a.innerHTML = '<p>one<p>two<ul><li>x</ul>'; console.log(a.innerHTML)"], 0],
    ["<div id=a></div>", ["let ran = false;", "document.getElementById('a').innerHTML = '<script>ran = true</scr' + 'ipt><b>after</b>'; console.log(ran, document.getElementById('a').childElementCount); document.getElementById('a').removeChild(document.getElementById('a').firstChild);"], 0],
    ["<p id=p>x</p>", ["const p = document.getElementById('p'); p.innerHTML = null; console.log(JSON.stringify(p.innerHTML)); p.innerHTML = 42; console.log(p.innerHTML)"], 0],
    ["<textarea id=t></textarea><style id=s></style>", ["const t = document.getElementById('t'); t.innerHTML = '<b>x</b>'; document.getElementById('s').innerHTML = 'p > a { color: red }'; console.log(t.innerHTML, t.childElementCount, document.getElementById('s').innerHTML)"], 0],
    ["<div id=a></div>", ["const a = document.getElementById('a'); a.innerHTML = 'a&nbsp;b &lt;c&gt; &copy; &#x1F600; &amp'; console.log(a.textContent, a.innerHTML)"], 0],
    ["<div id=a><span id=s>1</span></div>", ["const s = document.getElementById('s'); document.getElementById('a').innerHTML = '<em>2</em>'; console.log(s.parentNode, document.getElementById('s'), s.textContent)"], 0],
    ["<div id=a></div>", ["const a = document.getElementById('a'); a.innerHTML = '<a href=\"x\" title=\"q&quot;\" data-x>t</a><input disabled>'; console.log(a.innerHTML, a.firstChild.getAttribute('title'), a.firstChild.hasAttribute('data-x'))"], 0],
    ["<ul id=list></ul>", ["const items = ['<b>bold</b>', 'a & b', 'plain']; const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;'); document.getElementById('list').innerHTML = items.map((item) => '<li>' + esc(item) + '</li>').join('');", "console.log(document.querySelector('#list li:nth-child(2)').textContent)"], 0],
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
