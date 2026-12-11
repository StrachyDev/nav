// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-exception-programs.js 250 > tests/data/exception-programs.tsv
// Random programs that throw, catch, and leave `try`, `catch` and `finally`
// blocks by `break`, `continue`, labels and `return`, run by Node.js in a
// fresh realm each. Columns as in tests/data/library.tsv. A larger count
// and a seed give more programs for `nav-js batch`:
//   node tests/data/gen-exception-programs.js 3000 7 batch /tmp/exceptions
const fs = require("fs");
const vm = require("vm");
const count = Number(process.argv[2] || 250);
let seed = 0x5eed_7417_0b5e_55edn ^ BigInt(process.argv[3] || 0);
const next = () => { seed ^= seed >> 12n; seed ^= (seed << 25n) & 0xffffffffffffffffn; seed ^= seed >> 27n; return (seed * 0x2545f4914f6cdd1dn) & 0xffffffffffffffffn; };
const below = n => Number(next() % BigInt(n));
const pick = items => items[below(items.length)];
const THROWN = ["x", "\"t\" + x", "new Error(\"m\" + x)", "new TypeError(\"y\")", "new RangeError(\"r\" + x)", "null", "[x, 1]", "g(x + 5)"];
const RETURNED = ["x", "\"r\" + x", "log.length", "g(x)", "undefined"];
let labels = 0;
// `loops` lists the labels of the enclosing loops, `""` for one without.
const statements = (depth, loops) => {
  let out = "";
  const n = 1 + below(3);
  for (let k = 0; k < n; k++) out += statement(depth, loops) + " ";
  return out;
};
const statement = (depth, loops) => {
  const choices = depth > 0 ? 12 : 6;
  switch (below(choices)) {
    case 0: return `log += "s${below(10)}" + x;`;
    case 1: return `if (x === ${below(4)}) throw ${pick(THROWN)};`;
    case 2: return `if (x === ${below(4)}) return ${pick(RETURNED)};`;
    case 3:
      if (loops.length === 0) return `log += "n";`;
      {
        const label = pick(loops);
        const jump = pick(["break", "continue"]);
        return `if (i === ${below(3)}) ${jump}${label ? " " + label : ""};`;
      }
    case 4: return `if (x === ${below(4)}) null.p;`;
    case 5: return `log += g(x);`;
    case 6: case 7: case 8: {
      const catcher = below(3) !== 0;
      const finalizer = !catcher || below(2) === 0;
      let text = `try { ${statements(depth - 1, loops)}}`;
      if (catcher) {
        const body = pick([`log += "c" + (e instanceof Error ? e.message : e);`, `log += "c";`, `if (x === ${below(4)}) throw e;`, `log += typeof e;`]);
        text += ` catch (e) { ${body} ${statements(depth - 1, loops)}}`;
      }
      if (finalizer) text += ` finally { log += "f"; ${below(2) ? statements(depth - 1, loops) : ""}}`;
      return text;
    }
    case 9: case 10: {
      const label = below(2) ? "L" + labels++ : "";
      const loop = `for (let i = 0; i < 3; i++) { log += "i" + i; ${statements(depth - 1, [...loops, label])}}`;
      return label ? `${label}: ${loop}` : loop;
    }
    default: return `{ ${statements(depth - 1, loops)}}`;
  }
};
const lines = [];
const programs = [], expected = [];
for (let k = 0; k < count; k++) {
  labels = 0;
  const src = `let log = "";\nfunction g(y) { if (y > 6) throw "g" + y; return "G" + y; }\n`
    + `function f(x) { ${statements(3, [])}return "end"; }\n`
    + `let r = [];\nfor (let k = 0; k < 4; k++) { try { r.push(f(k)); } catch (e) { r.push("E" + (e instanceof Error ? e.name + ":" + e.message : e)); } }\n`
    + `log + "#" + r.join()`;
  let result;
  try { result = "ok\t" + JSON.stringify(new vm.Script(src).runInNewContext({})); }
  catch (e) { result = "error\tUncaught\t" + String(e); }
  if (process.argv[4] === "batch") { programs.push(src); expected.push(result); }
  else lines.push(JSON.stringify(src) + "\t" + JSON.stringify(result));
}
if (process.argv[4] === "batch") {
  fs.writeFileSync(process.argv[5] + "/programs.txt", programs.join("\n//---\n") + "\n");
  fs.writeFileSync(process.argv[5] + "/expected.txt", expected.join("\n") + "\n");
} else process.stdout.write(lines.join("\n") + "\n");
