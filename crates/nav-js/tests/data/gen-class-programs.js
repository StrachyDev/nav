// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-class-programs.js 200 > tests/data/class-programs.tsv
// Random class hierarchies, two or three levels deep: overriding methods
// that call `super`, accessors, static members, fields, constructors that
// throw or return objects, and errors of subclasses of `Error`, run by
// Node.js in a fresh realm each. Columns as in tests/data/library.tsv. A
// larger count and a seed give more programs for `nav-js batch`:
//   node tests/data/gen-class-programs.js 3000 7 batch /tmp/classes
const fs = require("fs");
const vm = require("vm");
const util = require("util");
const count = Number(process.argv[2] || 200);
let seed = 0xc1a5_5e5_0b1e_c7edn ^ BigInt(process.argv[3] || 0);
const next = () => { seed ^= seed >> 12n; seed ^= (seed << 25n) & 0xffffffffffffffffn; seed ^= seed >> 27n; return (seed * 0x2545f4914f6cdd1dn) & 0xffffffffffffffffn; };
const below = n => Number(next() % BigInt(n));
const pick = items => items[below(items.length)];

const NAMES = ["A", "B", "C"];
const program = () => {
  const levels = 2 + below(2);
  const base = below(4) === 0 ? "Error" : null;
  let src = "let log = [];\n";
  for (let level = 0; level < levels; level++) {
    const name = NAMES[level];
    const parent = level === 0 ? base : NAMES[level - 1];
    const derived = parent !== null;
    let body = "";
    // Fields.
    if (below(2)) body += `f${level} = ${pick(["1", "'x'", "this.constructor.name", "[" + level + "]", "() => this.tag"])}; `;
    if (below(3) === 0) body += `static s${level} = ${pick(["'st'", "this.name", "40 + " + level])}; `;
    // Constructor.
    if (below(3)) {
      let ctor = "";
      if (derived) {
        const before = below(4) === 0 ? "log.push('pre'); " : "";
        const args = parent === "Error" ? pick(["'msg'", "'m' + v", ""]) : "v + 1";
        ctor += before + `super(${args}); `;
      }
      ctor += pick(["", `this.tag = '${name}' + v; `, `log.push('${name}:' + v); `, `if (v === ${below(4)}) throw new TypeError('t${level}'); `]);
      if (below(6) === 0) ctor += `if (v === ${below(4)}) return {fake: true}; `;
      body += `constructor(v) { ${ctor}} `;
    }
    // Methods.
    const method = derived && parent !== "Error" && below(2) ? `return '${name}' + super.m(v);` : `return '${name}' + v;`;
    body += `m(v) { ${method} } `;
    if (below(2)) body += `get g() { return '${name}g' + (${derived && parent !== "Error" ? "super.g" : "''"}); } `;
    if (below(3) === 0) body += `set g(x) { log.push('set${name}' + x); } `;
    if (below(2)) body += `static make(v) { return new this(v); } `;
    if (below(3) === 0) body += `static id() { return '${name}' + ${derived && parent !== "Error" && below(2) ? "super.id ? super.id() : ''" : "''"}; } `;
    src += `class ${name}${parent ? " extends " + parent : ""} { ${body}}\n`;
  }
  const last = NAMES[levels - 1];
  const target = pick(NAMES.slice(0, levels));
  src += `let out = [];\nfor (let v = 0; v < 4; v++) {\n  try {\n    let o = ${below(3) === 0 ? target + ".make ? " + target + ".make(v) : new " + target + "(v)" : "new " + target + "(v)"};\n`;
  src += `    out.push(o.fake ? 'fake' : o.m(v));\n    out.push(String(o.g));\n    out.push(o instanceof ${NAMES[0]});\n    out.push(typeof o.f0 === 'function' ? o.f0() : o.f0);\n  } catch (e) {\n    out.push('E:' + (e instanceof Error ? e.name + '/' + e.message : e));\n  }\n}\n`;
  src += `out.push(typeof ${last}.id === 'function' ? ${last}.id() : 'noid', ${last}.s0, ${last}.s1, Object.getPrototypeOf(${last}) === ${levels > 1 ? NAMES[levels - 2] : "Function.prototype"});\n`;
  if (base === "Error") src += `try { throw new ${last}(9); } catch (e) { out.push(e instanceof Error, e.name, String(e).length > 0); }\n`;
  src += `log.join() + '#' + out.join()`;
  return src;
};
const lines = [], programs = [], expected = [];
for (let k = 0; k < count; k++) {
  const src = program();
  let result;
  try { result = "ok\t" + JSON.stringify(new vm.Script(src).runInNewContext({})); }
  catch (e) { result = "error\tUncaught\t" + (e && e.name !== undefined ? Error.prototype.toString.call(e) : String(e)); }
  if (process.argv[4] === "batch") { programs.push(src); expected.push(result); }
  else lines.push(JSON.stringify(src) + "\t" + JSON.stringify(result));
}
if (process.argv[4] === "batch") {
  fs.writeFileSync(process.argv[5] + "/programs.txt", programs.join("\n//---\n") + "\n");
  fs.writeFileSync(process.argv[5] + "/expected.txt", expected.join("\n") + "\n");
} else process.stdout.write(lines.join("\n") + "\n");
