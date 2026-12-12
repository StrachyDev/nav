// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-regexp-literals.js > tests/data/regexp-literals.tsv
// Generates tests/data/regexp-literals.tsv: regular expression literals,
// their early errors, a new object at each evaluation, and the places where
// a `/` starts one or divides, run by Node.js with the harness of
// tests/data/gen-regexp.js.
"use strict";
const util = require("util");
const vm = require("vm");

const cases = [
  // Literals.
  "/a/.test('cat')", "JSON.stringify(/(\\d+)-(\\d+)/.exec('10-20'))", "'a-b-c'.split(/-/)", "'aaa'.replace(/a/g, 'b')", "/a/g.flags", "/x/dgimsy.flags", "/x/u.unicode", "/[/]/.source", "/\\//.source",
  "/a\\/b/.source", "String(/a\\/b/g)", "typeof /a/", "/a/ instanceof RegExp", "/a/ === /a/", "function f() { return /a/g; } f() === f()", "/a/.constructor === RegExp", "Object.prototype.toString.call(/a/)",
  "let n = 0; for (let i = 0; i < 3; i++) { const re = /a/g; re.test('aa'); n += re.lastIndex; } n", "let re = /a/g; let n = 0; for (let i = 0; i < 3; i++) { re.test('aa'); n += re.lastIndex; } n",
  "/(?<y>\\d{4})/.exec('in 2024').groups.y", "'2024-01-02'.replace(/(\\d+)-(\\d+)-(\\d+)/, '$3/$2/$1')", "'a1b22c333'.match(/\\d+/g)", "'x'.search(/x/)", "/=/.test('=')", "/=+/.exec('a==b')[0]",
  "console.log(/a/g, [/b/i], {r: /c/m})", "/[a-z]+/i.exec('ABC def')[0]", "/^\\s*$/.test('  ')", "/\\bfoo\\b/.test('a foo b')", "/./s.test('\\n')", "/a.c/.test('a\\nc')",
  "JSON.stringify(/(a)|(b)/.exec('b'))", "/a{2,3}/.exec('aaaa')[0]", "/(?:ab)+/.exec('ababx')[0]", "/(?=a)a/.test('a')", "/(?<!a)b/.test('cb')", "/\\u{1F600}/u.test('😀')", "/😀/.test('😀')", "/[😀]/u.test('😀')",
  "let re = /a/y; [re.test('ba'), re.lastIndex]", "/a/.foo()", "/a/.lastIndex = 3", "let re = /a/; re.x = 1; console.log(re)", "JSON.stringify({r: /a/})", "/a/ + /b/", "`${/a/g}`", "/a/.exec(null)",
  // A `/` that starts a literal.
  "let r; if (true) r = /a/.test('a'); r", "let r = 0; if (true) /a/.test('a') ? r++ : r--; r", "let r; if (/a/.test('a')) r = 1; r", "while (false) /a/; 1", "function f() { return /x/; } f().source", "typeof /x/", "true ? /a/.source : /b/.source", "false ? /a/ : /b/.source",
  "[/a/, /b/].length", "({r: /a/}).r.source", "Array.of(/a/).length", "!/a/.test('b')", "'abc'.match(/b/).index", "let f = (a) => /x/.test(a); f('x')", "{} /a/.test('a')", "{ 1; } /b/.source",
  "let r; switch (1) { case 1: r = /a/.test('a'); } r", "`${/a/.source}${/b/.source}`", "/* c */ /a/.test('a')", "1 // /a/", "void /a/", "typeof typeof /a/", "let x; x = /a/; x.source", "let a = [1]; a.push(/z/); a[1].source",
  "do /a/; while (false); 'done'", "let o = {f(r) { return r.source; }}; o.f(/k/)", "for (const r of [/a/, /b/]) console.log(r.source)", "let t = 1; t += /a/.test('a'); t", "[1, 2].map(() => /a/).length",
  "let r; label: r = /a/.source; r", "let s = 'a'; s.replace(/a/, /b/.source)", "throw /thrown/", "new Array(/a/).length", "delete /a/.x",
  // A `/` that divides.
  "let a = 10, b = 2, g = 1; a / b / g", "(4) / 2", "[8][0] / 2", "let x = 1; x++ / 2", "'abc'.length / 1", "`tt`.length / 2", "let o = {valueOf() { return 6; }}; o / 2", "let y = {} / 1; y",
  "let b = 6, re = 2, g = 3; b\n/re/g", "let re = 1; re /2/ 1", "let x = 8; x /= 2; x", "let n = 9; n /2", "let f = () => 4; f() / 2", "let x = 4 / 2 / 1; x", "Math.PI / Math.PI", "1 /* c */ / 1",
  "let o = {in: 4}; o.in / 2", "let o = {if(a) { return a; }}; o.if(6) / 2 / 1", "let o = {return: 8}; o.return / 2 / 2", "let o = {typeof: 4}; o?.typeof / 2", "let o = {while: () => 9}; o.while() / 3",
  "let q = 10; q / /2/.source.length", "let a = [4]; a[0] /= 2; a", "let z = 8; (z) / 2", "let v = 3; v-- / 1",
  // Early errors.
  "/(/", "/(/u", "/a/gg", "/a/x", "/a", "/a\\\n/", "/[/", "1; /a/uv", "/a/i\\u0067", "function f() { /(/; } 1",
];

const render = v => Array.isArray(v) ? "[" + v.map(renderValue).join(", ") + "]"
  : "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
const renderFunction = f => f.name ? `[Function: ${f.name}]` : "[Function (anonymous)]";
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : typeof x === "function" ? renderFunction(x) : (x !== null && typeof x === "object" ? render(x) : String(x));
const showResult = v => typeof v === "string" ? JSON.stringify(v) : typeof v === "function" ? renderFunction(v) : (v !== null && typeof v === "object" ? render(v) : String(v));
const lines = [];
for (const source of cases) {
  const logged = [];
  let wellFormed = true;
  const log = (...args) => { wellFormed &&= util.format(...args).isWellFormed(); logged.push("log\t" + util.format(...args).replace(/(\n( *)at (?:[^\n()]* \([^\n()]*\)|[^\n ]*:\d+:\d+))+/g, (_, frame, indent) => "\n" + indent + "at <anonymous>")); };
  const context = vm.createContext({ console: { log } });
  const RealmError = vm.runInContext("Error", context);
  let result;
  let script;
  try { script = new vm.Script(source); }
  catch (e) { result = "error\tSyntax\t" + e.message; }
  if (script) {
    try {
      const value = script.runInContext(context);
      wellFormed &&= typeof value !== "string" || value.isWellFormed();
      result = "ok\t" + showResult(value);
    }
    catch (e) {
      result = "error\tUncaught\t" + (e instanceof RealmError ? Error.prototype.toString.call(e) : String(e));
    }
  }
  const line = [...logged, result].join("\n");
  // The engine's strings cannot hold half of a surrogate pair: it refuses
  // these, which tests/regexp.rs checks.
  if (!wellFormed) { process.stderr.write("half of a surrogate pair: " + source + "\n"); process.exitCode = 1; }
  lines.push(JSON.stringify(source) + "\t" + JSON.stringify(line));
}
process.stdout.write(lines.join("\n") + "\n");
process.stderr.write(lines.length + " cases\n");
