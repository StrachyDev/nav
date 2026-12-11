// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-object-operators.js > tests/data/object_operators.tsv
// Generates tests/data/object_operators.tsv: operator results with arrays and
// objects as operands, computed by Node.js. Columns: left, operator, right
// (empty for unary operators), expected value.
const encode = v => {
  if (v === undefined) return "undefined";
  if (v === null) return "null";
  if (typeof v === "boolean") return String(v);
  if (typeof v === "number") return Object.is(v, -0) ? "n:-0" : "n:" + String(v);
  if (typeof v === "string") return "s:" + JSON.stringify(v);
  if (typeof v === "object") return "o:" + render(v);
  throw new Error("unexpected result " + v);
};
// The rendering nav-js gives objects in results.
const render = v => {
  if (Array.isArray(v)) return "[" + v.map(renderValue).join(", ") + "]";
  return "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
};
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : (x !== null && typeof x === "object" ? render(x) : String(x));
const operands = ["[]", "[5]", "[1,2]", "({})", "[null]", "[[1]]", "[\"a\"]", "1", "\"a\"", "\"5\"", "null", "true"];
const objectish = s => s.includes("[") || s.includes("{");
const binary = ["+", "-", "*", "/", "%", "<", ">", "<=", ">=", "===", "!==", "&&", "||"];
const lines = [];
for (const l of operands) for (const r of operands) {
  if (!objectish(l) && !objectish(r)) continue;
  for (const op of binary) {
    if ((op === "===" || op === "!==") && objectish(l) && objectish(r)) continue; // identity of two literals
    lines.push([l, op, r, encode((0, eval)(`(${l}) ${op} (${r})`))].join("\t"));
  }
}
for (const op of ["-", "+", "!", "typeof"]) for (const x of operands) {
  if (!objectish(x)) continue;
  lines.push([x, op, "", encode((0, eval)(`${op} (${x})`))].join("\t"));
}
process.stdout.write(lines.join("\n") + "\n");
