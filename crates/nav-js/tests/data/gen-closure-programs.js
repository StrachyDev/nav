// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory, then compare with `nav-js batch`:
//   node tests/data/gen-closure-programs.js /tmp/closures 2000
//   cargo run -p nav-js --release -- batch /tmp/closures/programs.txt > /tmp/closures/actual.txt
//   diff /tmp/closures/actual.txt /tmp/closures/expected.txt
// The grammar is the one of `random_closure_programs_agree_three_ways` in
// tests/functions.rs.
// Random closure programs evaluated by Node.js. Writes programs.txt
// (separated by //---) and expected.txt, in the format of `nav-js batch`.
const fs = require("fs");
const dir = process.argv[2];
const count = Number(process.argv[3] || 2000);
let seed = 0x2545f4914f6cdd1dn;
const next = () => { seed ^= seed >> 12n; seed ^= (seed << 25n) & 0xffffffffffffffffn; seed ^= seed >> 27n; return (seed * 0x2545f4914f6cdd1dn) & 0xffffffffffffffffn; };
const below = n => Number(next() % BigInt(n));
const pick = items => items[below(items.length)];
const LEAVES = ["0", "1", "-1", "2.5", "\"a\"", "\"\"", "true", "null", "undefined", "[1]", "({})", "c", "k.get()", "o.v", "fs.length", "NaN"];
const leaf = () => pick(LEAVES);
const stmt = (n) => {
  switch (below(24)) {
    case 0: return "note(k.inc());";
    case 1: return `note(k.add(${leaf()}));`;
    case 2: return `note(fs[${below(7) === 0 ? 3 : below(3)}](${leaf()}));`;
    case 3: return `note(o.m(${leaf()}));`;
    case 4: return `note(o.n.call(p, ${leaf()}));`;
    case 5: return `note(o.m.apply(p, [${leaf()}]));`;
    case 6: return `note(o.m.bind(p, ${leaf()})());`;
    case 7: return `c = ${leaf()}; const g${n} = () => c; c = ${leaf()}; note(g${n}());`;
    case 8: return `note(typeof fs[${below(4)}]);`;
    case 9: return `note((x => y => x + y)(${leaf()})(${leaf()}));`;
    case 10: return below(4) === 0 ? "note(o.v());" : "note(o.m(o.v));";
    case 11: return below(4) === 0 ? "note(o.missing(note(1)));" : "note(p.m(note(3)));";
    case 12: return `o.v = ${leaf()};`;
    case 13: return "note(k.self() === k);";
    case 14: return `{ let t = ${leaf()}; const h = function fact(n) { return n <= 0 ? t : fact(n - 1) + 1; }; note(h(2)); }`;
    case 15: return "note(fs.length + fs[0].length + o.m.length);";
    case 16: return "note(k.get.name + k.inc.name + o.n.name + note.name);";
    case 17: return "note(\"\" + ((a) => a * 2));";
    case 18: return `note(mk(${leaf()}).add(${leaf()}));`;
    case 19: return `const q${n} = {f: note}; note(q${n}.f(${leaf()}));`;
    case 20: return "note(note(1) + note(2));";
    case 21: return `let u${n}; note(u${n} === undefined ? "u" : u${n}());`;
    case 22: return `{ const acc = []; for (let i = 0; i < 3; i++) { acc[i] = () => i * ${leaf()}; } note(acc[0]() + "," + acc[2]()); }`;
    default: return `{ let x = ${leaf()}; const f = () => { x = x + 1; return x; }; f(); note(f() + x); }`;
  }
};
const render = v => Array.isArray(v) ? "[" + v.map(renderValue).join(", ") + "]"
  : "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : typeof x === "function" ? (x.name ? `[Function: ${x.name}]` : "[Function (anonymous)]") : (x !== null && typeof x === "object" ? render(x) : String(x));
const show = v => typeof v === "string" ? JSON.stringify(v) : typeof v === "function" ? renderValue(v) : (v !== null && typeof v === "object" ? render(v) : String(Object.is(v, -0) ? "-0" : v));
const PRELUDE = `let log = "";
function note(x) { log = log + "|" + x; return x; }
let c = 0;
function mk(start) { let n = start; return { inc: () => ++n, add: (k) => { n = n + k; return n; }, get: () => n, self() { return this; } }; }
const k = mk(LEAF1);
const fs = [];
for (let i = 0; i < 3; i++) { let j = note(i); fs[i] = (x) => i + j + x; }
const o = { v: LEAF2, m(a) { return this.v + a; }, n: function (b) { return this.m(b) + "!"; } };
const p = { v: LEAF3, m(a) { return "p" + this.v + a; } };
`;
const programs = [], expected = [];
for (let i = 0; i < count; i++) {
  let src = PRELUDE.replace("LEAF1", pick(["0", "1", "\"s\"", "null"])).replace("LEAF2", pick(["1", "\"v\"", "[2]"])).replace("LEAF3", pick(["10", "\"p\"", "true"]));
  for (let j = 0; j < 6; j++) src += stmt(j) + "\n";
  src += `log + "#" + c + "#" + k.get() + "#" + o.v;`;
  programs.push(src);
  try { expected.push("ok\t" + show((0, eval)(src))); }
  catch (e) { expected.push("error\tUncaught\t" + e.constructor.name + ": " + e.message); }
}
fs.writeFileSync(dir + "/programs.txt", programs.join("\n//---\n") + "\n");
fs.writeFileSync(dir + "/expected.txt", expected.join("\n") + "\n");
