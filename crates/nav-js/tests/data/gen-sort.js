// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-sort.js > tests/data/sort.tsv
// Generates tests/data/sort.tsv: sorts of arrays of 5 to 3000 mixed values
// with consistent and inconsistent comparisons, where the result and the
// number of comparisons depend on the algorithm. Columns as in
// tests/data/library.tsv.
const vm = require("vm");
let seed = 12345;
const rnd = () => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed; };
const lines = [];
for (let n = 0; n < 45; n++) {
  const len = [5, 30, 63, 64, 65, 100, 257, 1000, 3000][n % 9];
  const kind = rnd() % 6;
  let src = `let s = ${rnd() % 1000}; const rnd = () => { s = (s * 1103515245 + 12345) % 2147483648; return s; }; `;
  src += `const a = []; for (let i = 0; i < ${len}; i++) { const r = rnd() % 7; a.push(r === 0 ? "s" + (rnd() % 50) : r === 1 ? undefined : rnd() % ${[10, 1000, 100000][n % 3]}); } `;
  src += "let calls = 0; ";
  const cmp = ["(x, y) => { calls++; return x - y; }", "(x, y) => { calls++; return (rnd() % 3) - 1; }", "(x, y) => { calls++; return y < x ? 1 : -1; }",
    "(x, y) => { calls++; return String(x).length - String(y).length; }", "(x, y) => { calls++; return x > y; }", "undefined"][kind];
  src += `a.sort(${cmp}); JSON.stringify([calls, a.slice(0, 40), a.slice(-5), a.length]);`;
  let result;
  try { result = "ok\t" + JSON.stringify(new vm.Script(src).runInNewContext({})); } catch (e) { result = "error\tUncaught\t" + e.constructor.name + ": " + e.message; }
  lines.push(JSON.stringify(src) + "\t" + JSON.stringify(result));
}
process.stdout.write(lines.join("\n") + "\n");
