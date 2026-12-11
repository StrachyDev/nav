// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory:
//   node tests/data/gen-promise-programs.js 300 > tests/data/promise-programs.tsv
// Random graphs of promises whose callbacks log: executors, `then`,
// `catch`, `finally`, thenables, the combinators, `withResolvers`, `try`,
// resolving functions called later, `queueMicrotask`, and the display of
// promises. Run by Node.js as tests/data/gen-promises.js runs its cases,
// with the same end of run. Columns as in tests/data/library.tsv. A larger
// count and a seed give more programs for `nav-js batch`:
//   node tests/data/gen-promise-programs.js 5000 7 batch /tmp/promises
//   cargo run -p nav-js --release -- batch /tmp/promises/programs.txt > /tmp/promises/actual.txt
//   diff /tmp/promises/actual.txt /tmp/promises/expected.txt
// `check` instead of `batch` runs each program in its own `node` process
// too, with Node.js's own `queueMicrotask` and end of run, and reports the
// programs whose lines or outcome differ from this harness's:
//   node tests/data/gen-promise-programs.js 300 7 check
const childProcess = require("child_process");
const fs = require("fs");
const util = require("util");
const vm = require("vm");
const count = Number(process.argv[2] || 300);
let seed = 0x9e37_79b9_7f4a_7c15n ^ BigInt(process.argv[3] || 0);
const next = () => { seed ^= seed >> 12n; seed ^= (seed << 25n) & 0xffffffffffffffffn; seed ^= seed >> 27n; return (seed * 0x2545f4914f6cdd1dn) & 0xffffffffffffffffn; };
const below = n => Number(next() % BigInt(n));
const pick = items => items[below(items.length)];

let labels = 0;
let promises = 0;
const label = prefix => prefix + labels++;
const existing = () => promises > 0 ? "p" + below(promises) : "Promise.resolve(0)";
const VALUES = ["1", "2", "'s'", "null", "undefined", "[1, 2]", "{ k: 1 }", "new Error('e')", "Promise.resolve(3)", "{ then(r) { log('th', 7); r(7); } }", "{ then(r, j) { j('tj'); } }"];
const value = () => {
  switch (below(12)) {
    case 0: return existing();
    case 1: return below(4) === 0 ? "Promise.reject('r')" : "Promise.resolve('q')";
    default: return pick(VALUES);
  }
};
const handler = depth => {
  const name = label("h");
  const body = pick([
    `return ${value()};`,
    `return ${value()};`,
    `throw ${value()};`,
    "",
    `queueMicrotask(() => log("${name}q"));`,
    `if (resolvers.length > 0) resolvers.shift()(${value()});`,
    depth > 0 ? `return ${promise(depth - 1)};` : `return ${value()};`,
  ]);
  return `(v) => { log("${name}", v); ${body} }`;
};
const finallyHandler = () => {
  const name = label("f");
  return `() => { log("${name}"); ${pick(["", "", `return ${value()};`, `throw ${value()};`])} }`;
};
const list = depth => {
  const n = below(4);
  const items = [];
  for (let k = 0; k < n; k++) items.push(below(3) === 0 && depth > 0 ? promise(depth - 1) : value());
  return items.join(", ");
};
const promise = depth => {
  switch (below(depth > 0 ? 16 : 7)) {
    case 0: return `Promise.resolve(${value()})`;
    case 1: return `Promise.reject(${value()})`;
    case 2: {
      const body = pick([`res(${value()});`, `rej(${value()});`, "resolvers.push(res);", "resolvers.push(rej);", `throw ${value()};`, `res(${value()}); rej(1);`]);
      return `new Promise((res, rej) => { log("${label("e")}"); ${body} })`;
    }
    case 3: return `${existing()}.then(${handler(depth)})`;
    case 4: return `${existing()}.then(${handler(depth)}, ${handler(depth)})`;
    case 5: return `${existing()}.catch(${handler(depth)})`;
    case 6: return `${existing()}.finally(${finallyHandler()})`;
    case 7: return `Promise.all([${list(depth)}])`;
    case 8: return `Promise.allSettled([${list(depth)}])`;
    case 9: return `Promise.any([${list(depth)}])`;
    case 10: return `Promise.race([${list(depth)}])`;
    case 11: {
      const body = pick([`r(${value()});`, `j(${value()});`, `throw ${value()};`, `r(${value()}); j(0);`, "resolvers.push(r);"]);
      return `Promise.resolve({ then(r, j) { log("${label("t")}"); ${body} } })`;
    }
    case 12: return `Promise.try(() => { log("${label("y")}"); ${pick([`return ${value()};`, `throw ${value()};`])} })`;
    case 13: return `(() => { const w = Promise.withResolvers(); resolvers.push(${pick(["w.resolve", "w.reject"])}); return w.promise; })()`;
    case 14: return `${existing()}.then(${handler(depth)}).catch(${handler(depth)})`;
    default: return `new Promise((res) => res(${promise(depth - 1)}))`;
  }
};
const statement = () => {
  switch (below(10)) {
    case 0: case 1: case 2: case 3: {
      const text = `const p${promises} = ${promise(2)};`;
      promises++;
      return text;
    }
    case 4: return `${existing()}.then(${handler(1)});`;
    case 5: {
      const name = label("q");
      const body = pick(["", `if (resolvers.length > 0) resolvers.shift()(${value()});`, `${existing()}.then(${handler(0)});`, `console.log(${existing()});`, below(6) === 0 ? `throw ${value()};` : ""]);
      return `queueMicrotask(() => { log("${name}"); ${body} });`;
    }
    case 6: return `if (resolvers.length > 0) resolvers.shift()(${value()});`;
    case 7: return `log("${label("s")}");`;
    case 8: return `console.log(${existing()});`;
    default: return `${existing()}.finally(${finallyHandler()});`;
  }
};
const program = () => {
  labels = 0;
  promises = 0;
  let src = "function log(a, b) { console.log(a, b); }\nconst resolvers = [];\n";
  const n = 4 + below(9);
  for (let k = 0; k < n; k++) src += statement() + "\n";
  for (let k = 0; k < promises; k++) if (below(5) !== 0) src += `p${k}.catch(() => {});\n`;
  src += "resolvers.length";
  return src;
};

// The harness of tests/data/gen-promises.js.
const frames = /(\n( *)at (?:[^\n()]* \([^\n()]*\)|[^\n ]*:\d+:\d+|<anonymous>))+/g;
const normalize = text => text.replace(frames, (_, frame, indent) => "\n" + indent + "at <anonymous>");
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
  if (!current) throw new Error("a rejection outside any program");
  current.unhandled.push(reason);
});
async function run(source) {
  const state = { logged: [], stopped: false, failure: undefined, unhandled: [] };
  current = state;
  const log = (...args) => { if (!state.stopped) state.logged.push("log\t" + normalize(util.format(...args))); };
  const sandbox = { console: { log } };
  const context = vm.createContext(sandbox, { microtaskMode: "afterEvaluate" });
  vm.runInContext(STACKS, context)(host);
  sandbox.queueMicrotask = vm.runInContext(QUEUE, context)((e) => {
    if (!state.stopped) { state.stopped = true; state.failure = { value: e }; }
  });
  const RealmError = vm.runInContext("Error", context);
  const describe = e => e instanceof RealmError ? Error.prototype.toString.call(e) : String(e);
  let value;
  let thrown;
  try { value = new vm.Script(source).runInContext(context); }
  catch (e) { thrown = { value: e }; }
  await new Promise((resolve) => setImmediate(resolve));
  let result;
  if (thrown) result = "error\tUncaught\t" + describe(thrown.value);
  else if (state.failure) result = "error\tUncaught\t" + describe(state.failure.value);
  else if (state.unhandled.length > 0) result = "error\tUncaught\t" + describe(state.unhandled[0]);
  else result = "ok\t" + show(value);
  current = null;
  return { logged: state.logged, result };
}

// Runs `source` in its own `node` process: its lines, and whether it ended
// on an uncaught exception or rejection.
const CHILD = `
const vm = require("vm");
const util = require("util");
const frames = ${frames};
const host = (file) => typeof file === "string" && (file.startsWith("node:") || file.startsWith("[eval]"));
Error.prepareStackTrace = (error, sites) => Error.prototype.toString.call(error)
  + sites.filter((site) => !host(site.getFileName())).map((site) => "\\n    at " + site).join("");
console.log = (...args) => require("fs").writeSync(1, JSON.stringify("log\\t" + util.format(...args).replace(frames, (_, frame, indent) => "\\n" + indent + "at <anonymous>")) + "\\n");
vm.runInThisContext(require("fs").readFileSync(0, "utf8"));
`;
const inProcess = source => {
  const child = childProcess.spawnSync(process.execPath, ["-e", CHILD], { input: source, encoding: "utf8" });
  const logged = child.stdout.split("\n").filter(line => line !== "").map(line => JSON.parse(line));
  return { logged, failed: child.status !== 0 };
};

(async () => {
  const mode = process.argv[4];
  const lines = [];
  const programs = [];
  const expected = [];
  let differ = 0;
  for (let k = 0; k < count; k++) {
    const src = program();
    const { logged, result } = await run(src);
    if (mode === "check") {
      const child = inProcess(src);
      const same = JSON.stringify(child.logged) === JSON.stringify(logged) && child.failed === result.startsWith("error\t");
      if (!same) {
        differ++;
        process.stdout.write(`--- program ${k}\n${src}\nharness: ${JSON.stringify([...logged, result])}\nnode:    ${JSON.stringify(child)}\n`);
      }
    } else if (mode === "batch") {
      programs.push(src);
      expected.push([...logged, result].join("\n"));
    } else {
      lines.push(JSON.stringify(src) + "\t" + JSON.stringify([...logged, result].join("\n")));
    }
  }
  if (mode === "check") process.stdout.write(`${differ} of ${count} differ\n`);
  else if (mode === "batch") {
    fs.writeFileSync(process.argv[5] + "/programs.txt", programs.join("\n//---\n") + "\n");
    fs.writeFileSync(process.argv[5] + "/expected.txt", expected.join("\n") + "\n");
  } else process.stdout.write(lines.join("\n") + "\n");
})();
