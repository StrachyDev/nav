// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-async-programs.js 200 > tests/data/async-programs.tsv
// Random programs whose async functions await values of every kind, in
// loops and `try`, call each other, and interleave with promise chains,
// run by Node.js with the harness of tests/data/gen-async.js. A larger
// count and a seed give more programs for `nav-js batch`:
//   node tests/data/gen-async-programs.js 3000 7 batch /tmp/async
const fs = require("fs");
const util = require("util");
const vm = require("vm");
const count = Number(process.argv[2] || 200);
let seed = 0xa5_9c_0de_1234_5678n ^ BigInt(process.argv[3] || 0);
const next = () => { seed ^= seed >> 12n; seed ^= (seed << 25n) & 0xffffffffffffffffn; seed ^= seed >> 27n; return (seed * 0x2545f4914f6cdd1dn) & 0xffffffffffffffffn; };
const below = n => Number(next() % BigInt(n));
const pick = items => items[below(items.length)];
const VALUES = ["null", "1", "'s'", "Promise.resolve(2)", "{then(r) { r(3); }}", "new Promise((r) => r(4))", "Promise.reject('rj')", "x"];
const GOOD = ["null", "1", "Promise.resolve(2)", "{then(r) { r(3); }}", "new Promise((r) => r(4))", "x"];
const statements = (index, depth) => {
  let out = "";
  const n = 1 + below(3);
  for (let k = 0; k < n; k++) out += statement(index, depth) + " ";
  return out;
};
const statement = (index, depth) => {
  switch (below(depth > 0 ? 9 : 6)) {
    case 0: return `console.log('a${index}', x);`;
    case 1: return `await ${pick(VALUES)};`;
    case 2: return `x = x + (await ${pick(GOOD)} ?? 0);`;
    case 3: return `if (x > ${below(6)}) return x;`;
    case 4: return index > 0 ? `x = x + (await a${below(index)}(x)) ;` : `console.log('first', await ${pick(GOOD)});`;
    case 5: return `console.log('v', await ${pick(GOOD)});`;
    case 6: return `try { ${statements(index, depth - 1)}} catch (e) { console.log('c${index}', String(e)); ${below(2) ? "await null;" : ""} }`;
    case 7: return `for (let i = 0; i < 2; i++) { ${statements(index, depth - 1)}console.log('i', i); }`;
    default: return `return await ${pick(VALUES)};`;
  }
};
const program = () => {
  const functions = 1 + below(3);
  let src = "";
  for (let index = 0; index < functions; index++) {
    src += `async function a${index}(x) { ${statements(index, 2)}return 'end${index}'; }\n`;
  }
  for (let index = 0; index < functions; index++) {
    src += `a${index}(${below(4)}).then((v) => console.log('r${index}', v), (e) => console.log('e${index}', String(e)));\n`;
  }
  src += "Promise.resolve().then(() => console.log('p1')).then(() => console.log('p2')).then(() => console.log('p3'));\nconsole.log('sync');";
  return src;
};
const frames = /(\n( *)at (?:[^\n()]* \([^\n()]*\)|[^\n ]*:\d+:\d+|<anonymous>))+/g;
const normalize = text => text.replace(frames, (_, frame, indent) => "\n" + indent + "at <anonymous>");
// The stacks of a realm, as V8 writes them, without the host's frames.
const host = file => typeof file === "string" && (file.startsWith("node:") || file === __filename);
const STACKS = `(host) => {
  Error.prepareStackTrace = (error, sites) => Error.prototype.toString.call(error)
    + sites.filter((site) => !host(site.getFileName())).map((site) => "\\n    at " + site).join("");
}`;
const render = v => Array.isArray(v) ? "[" + v.map(renderValue).join(", ") + "]"
  : "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
const renderFunction = f => f.name ? `[Function: ${f.name}]` : "[Function (anonymous)]";
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : typeof x === "function" ? renderFunction(x) : (x !== null && typeof x === "object" ? render(x) : String(x));
const show = v => typeof v === "string" ? JSON.stringify(v) : typeof v === "function" ? renderFunction(v) : (v !== null && typeof v === "object" ? render(v) : String(v));

// `queueMicrotask` for a realm: one job on the realm's own queue, queued at
// once like Node.js's, whose exception escapes to `report`.
const QUEUE = `(report) => {
  const resolved = Promise.resolve();
  const then = Promise.prototype.then;
  return {
    queueMicrotask(callback) {
      if (typeof callback !== "function") throw new TypeError("not in the table");
      then.call(resolved, () => { try { callback(); } catch (e) { report(e); } });
    },
  }.queueMicrotask;
}`;

let current = null;
process.on("unhandledRejection", (reason) => {
  if (!current) throw new Error("a rejection outside any case");
  current.unhandled.push(reason);
});

// Runs `source` as `node` would, and returns its row.
async function run(source) {
  const state = { logged: [], stopped: false, failure: undefined, unhandled: [] };
  current = state;
  const log = (...args) => { if (!state.stopped) state.logged.push("log\t" + normalize(util.format(...args))); };
  const sandbox = {};
  const context = vm.createContext(sandbox, { microtaskMode: "afterEvaluate" });
  // A console made in the realm: a host function as a reaction would run
  // on the host's queue, after the realm's.
  sandbox.console = vm.runInContext("(log) => { const l = (...a) => log(...a); return { log: l, info: l, warn: l, error: l, debug: l }; }", context)(log);
  vm.runInContext(STACKS, context)(host);
  sandbox.queueMicrotask = vm.runInContext(QUEUE, context)((e) => {
    if (!state.stopped) { state.stopped = true; state.failure = { value: e }; }
  });
  const RealmError = vm.runInContext("Error", context);
  const describe = e => e instanceof RealmError ? Error.prototype.toString.call(e) : String(e);
  let result;
  let script;
  try { script = new vm.Script(source); }
  catch (e) { result = "error\tSyntax\t" + e.message; }
  if (script) {
    let value;
    let thrown;
    try { value = script.runInContext(context); }
    catch (e) { thrown = { value: e }; }
    // Node.js reports unhandled rejections once the realm's queue drained.
    await new Promise((resolve) => setImmediate(resolve));
    if (thrown) result = "error\tUncaught\t" + describe(thrown.value);
    else if (state.failure) result = "error\tUncaught\t" + describe(state.failure.value);
    else if (state.unhandled.length > 0) result = "error\tUncaught\t" + describe(state.unhandled[0]);
    else result = "ok\t" + show(value);
  }
  current = null;
  return JSON.stringify(source) + "\t" + JSON.stringify([...state.logged, result].join("\n"));
}

(async () => {
  const lines = [], programs = [], expected = [];
  for (let k = 0; k < count; k++) {
    const src = program();
    const row = await run(src);
    if (process.argv[4] === "batch") {
      programs.push(src);
      expected.push(JSON.parse(row.slice(row.indexOf("\t") + 1)));
    } else lines.push(row);
  }
  if (process.argv[4] === "batch") {
    fs.writeFileSync(process.argv[5] + "/programs.txt", programs.join("\n//---\n") + "\n");
    fs.writeFileSync(process.argv[5] + "/expected.txt", expected.join("\n") + "\n");
  } else process.stdout.write(lines.join("\n") + "\n");
})();
