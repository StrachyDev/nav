// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory, then compare with `nav-js batch`:
//   node tests/data/gen-library-programs.js /tmp/library 2000
//   cargo run -p nav-js --release -- batch /tmp/library/programs.txt > /tmp/library/actual.txt
//   diff /tmp/library/actual.txt /tmp/library/expected.txt
// Random programs that chain array methods with callbacks, strings, JSON,
// Math and console.log. Writes programs.txt (separated by //---) and
// expected.txt, in the format of `nav-js batch`.
const fs = require("fs");
const util = require("util");
const vm = require("vm");
const dir = process.argv[2];
const count = Number(process.argv[3] || 2000);
let seed = 0x1234_5678_9abc_def1n;
const next = () => { seed ^= seed >> 12n; seed ^= (seed << 25n) & 0xffffffffffffffffn; seed ^= seed >> 27n; return (seed * 0x2545f4914f6cdd1dn) & 0xffffffffffffffffn; };
const below = n => Number(next() % BigInt(n));
const pick = items => items[below(items.length)];
const DATA = ["[3, 1, 4, 1, 5, 9, 2, 6]", "[10, -2, 7.5, 0, 33]", "[\"b\", \"a\", \"c\", \"ab\"]", "[1, \"2\", null, true, [3]]", "[]"];
const LEAF = ["0", "1", "2", "-1", "0.5", "\"x\"", "\"\"", "null", "true", "acc", "data.length", "words.length"];
const MAP = ["x * 2", "x + i", "String(x) + i", "x % 3", "typeof x", "x > 2", "[x]", "x === 1 ? 'one' : x"];
const PRED = ["x", "!x", "i % 2 === 0", "typeof x === 'number'", "x > 1", "String(x).length > 1"];
const WORD = ["toUpperCase()", "slice(1)", "charAt(0)", "padEnd(6, '.')", "split('').reverse().join('')", "repeat(2)", "length", "indexOf('o')", "at(-1)", "trim()"];
const leaf = () => pick(LEAF);
const stmt = () => {
  switch (below(18)) {
    case 0: return `acc = data.map((x, i) => ${pick(MAP)}).filter((x, i) => ${pick(PRED)}).length;`;
    case 1: return `acc = data.reduce((a, x, i) => a + (${pick(MAP)}), ${leaf()});`;
    case 2: return `acc = words.map((w) => w.${pick(WORD)}).join(${pick(["'-'", "''", "undefined", "', '"])});`;
    case 3: return pick(["data.sort();", "data.sort((a, b) => a - b);", "data.sort((a, b) => String(b).localeCompare === undefined);", "data.reverse();"]).replace("String(b).localeCompare === undefined", "(a > b) - (a < b)");
    case 4: return `data.push(${leaf()}); acc = data.length;`;
    case 5: return `acc = data.pop();`;
    case 6: return `acc = data.splice(${below(3)}, ${below(3)}, ${leaf()}).length;`;
    case 7: return `acc = JSON.stringify({k: data.slice(0, ${below(4)}), acc: acc, n: words.length});`;
    case 8: return `acc = JSON.parse(JSON.stringify(data)).length + ${leaf()};`;
    case 9: return `acc = Math.${pick(["max", "min"])}(${leaf()}, data.length, ${below(10)});`;
    case 10: return `acc = String(acc).padStart(${below(8)}, "*").slice(-${1 + below(5)});`;
    case 11: return `console.log(acc, data.slice(0, 3), words.length);`;
    case 12: return `acc = data.indexOf(${leaf()}) + data.includes(${leaf()});`;
    case 13: return `acc = typeof acc === "number" ? acc.toFixed(${below(3)}) : acc;`;
    case 14: return `acc = Object.keys({b: 1, 2: acc, a: data}).concat(Object.values({z: acc})).join("|");`;
    case 15: return `acc = data.find((x, i) => ${pick(PRED)}) ?? "none";`.replace(" ?? \"none\"", "");
    case 16: return `acc = words.filter((w) => w.length > ${below(5)}).map((w, i) => i + w).join();`;
    default: return `acc = [...""].length;`.replace('[...""].length', `data.some((x, i) => ${pick(PRED)}) + data.every((x, i) => ${pick(PRED)})`);
  }
};
const render = v => Array.isArray(v) ? "[" + v.map(renderValue).join(", ") + "]"
  : "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
const renderFunction = f => f.name ? `[Function: ${f.name}]` : "[Function (anonymous)]";
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : typeof x === "function" ? renderFunction(x) : (x !== null && typeof x === "object" ? render(x) : String(x));
const show = v => typeof v === "string" ? JSON.stringify(v) : typeof v === "function" ? renderFunction(v) : (v !== null && typeof v === "object" ? render(v) : String(v));
const programs = [], expected = [];
for (let n = 0; n < count; n++) {
  let src = `const data = ${pick(DATA)};\nconst words = "the quick brown fox jumps".split(" ");\nlet acc = ${leaf().replace("acc", "0")};\n`;
  for (let j = 0; j < 6; j++) src += stmt() + "\n";
  src += "JSON.stringify([acc, data, words]);";
  programs.push(src);
  const logged = [];
  const log = (...args) => { logged.push("log\t" + util.format(...args)); };
  let result;
  try { result = "ok\t" + show(new vm.Script(src).runInNewContext({ console: { log } })); } catch (e) { result = "error\tUncaught\t" + e.constructor.name + ": " + e.message; }
  expected.push([...logged, result].join("\n"));
}
fs.writeFileSync(dir + "/programs.txt", programs.join("\n//---\n") + "\n");
fs.writeFileSync(dir + "/expected.txt", expected.join("\n") + "\n");
