// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory, with Node.js 24 in the UTC time zone:
//   TZ=UTC node tests/data/gen-date-programs.js 300 > tests/data/date-programs.tsv
// Random programs of dates: constructions in every form (fields with
// overflow, fractions, NaN and conversions, ISO strings, strings of
// `toString` and `toUTCString`), setters with any number of arguments of
// any kind, getters, formats, `Date.parse` of what the formats give back,
// `Date.UTC`, arithmetic, comparisons and JSON. Run by Node.js in a fresh
// realm each; columns as in tests/data/library.tsv, and the name of the
// zone made English as in tests/data/gen-dates.js. A larger count and a
// seed give more programs for `nav-js batch`:
//   TZ=UTC node tests/data/gen-date-programs.js 5000 7 batch /tmp/dates
//   cargo run -p nav-js --release -- batch /tmp/dates/programs.txt > /tmp/dates/actual.txt
//   diff /tmp/dates/actual.txt /tmp/dates/expected.txt
// With `parse` instead of `batch`, each program is `Date.parse` of a string
// made by mutating a string V8 reads: the engine reads some, gives NaN for
// others and refuses the rest, which only V8's legacy parser reads, so the
// comparison skips the refusals and counts them:
//   TZ=UTC node tests/data/gen-date-programs.js 20000 7 parse /tmp/parse
//   cargo run -p nav-js --release -- batch /tmp/parse/programs.txt > /tmp/parse/actual.txt
//   node tests/data/gen-date-programs.js compare /tmp/parse
const fs = require("fs");
const util = require("util");
const vm = require("vm");

if (process.argv[2] === "compare") {
  const dir = process.argv[3];
  const expected = fs.readFileSync(dir + "/expected.txt", "utf8").split("\n");
  const actual = fs.readFileSync(dir + "/actual.txt", "utf8").split("\n");
  const programs = fs.readFileSync(dir + "/programs.txt", "utf8").split("\n//---\n");
  let same = 0, refused = 0, differ = 0;
  for (let i = 0; i < programs.length; i++) {
    if (actual[i] === expected[i]) same++;
    else if (actual[i].startsWith("error\tUnsupported\t")) refused++;
    else { differ++; if (differ <= 20) console.log(programs[i].trim(), "\n  expected:", expected[i], "\n  actual:  ", actual[i]); }
  }
  console.log(`${programs.length} programs: ${same} identical, ${refused} refused, ${differ} different`);
  process.exit(differ === 0 ? 0 : 1);
}

if (process.env.TZ !== "UTC" || new Date(0).getTimezoneOffset() !== 0) {
  throw new Error("run with TZ=UTC");
}
const english = new Intl.DateTimeFormat("en-US", { timeZone: "UTC", timeZoneName: "long" })
  .formatToParts(0).find(part => part.type === "timeZoneName").value;
const local = /\(([^()]*)\)$/.exec(new Date(0).toString())[1];
const normalise = text => text.split(`GMT+0000 (${local})`).join(`GMT+0000 (${english})`);

const count = Number(process.argv[2] || 300);
let seed = 0xda7e_5eed_0c10_c4a1n ^ BigInt(process.argv[3] || 0);
const next = () => { seed ^= seed >> 12n; seed ^= (seed << 25n) & 0xffffffffffffffffn; seed ^= seed >> 27n; return (seed * 0x2545f4914f6cdd1dn) & 0xffffffffffffffffn; };
const below = n => Number(next() % BigInt(n));
const pick = items => items[below(items.length)];
const pad = (n, width) => String(n).padStart(width, "0");

const TIMES = ["0", "-1", "1", "86400000", "-86400000", "951782400000", "946684799999", "1592216430567", "-62135596800000", "-62167219200000",
  "-62198755200001", "-123456789012345", "253402300800000", "3e14", "8.64e15", "-8.64e15", "8.64e15 - 1", "-6e13", "1e12", "NaN", "1234567890123", "-2208988800000"];
// Arguments of any kind: small and large, negative, fractions, NaN, what
// converts to a number.
const VALUES = ["0", "1", "-1", "2", "11", "12", "13", "-13", "23", "24", "28", "29", "30", "31", "32", "59", "60", "61", "99", "100", "999", "1000",
  "-1000", "2.5", "-2.5", "0.9", "-0.9", "NaN", "undefined", "null", "true", "'7'", "''", "Infinity", "-Infinity", "1e8", "-1e8", "1e15", "8.64e15",
  "275760", "-271821", "2000", "1900", "2100", "1970", "-4", "0", "49", "50", "[3]", "{valueOf() { return 2; }}", "1e7", "-1e7", "-0", "86400000", "3600000"];
const YEARS = ["2020", "2000", "1900", "1970", "0", "-1", "99", "49", "50", "100", "275760", "-271821", "2100", "-4", "10000", "1e6", "NaN", "2020.7", "'2021'"];
const SETTERS = { setMilliseconds: 1, setSeconds: 2, setMinutes: 3, setHours: 4, setDate: 1, setMonth: 2, setFullYear: 3, setYear: 1, setTime: 1,
  setUTCMilliseconds: 1, setUTCSeconds: 2, setUTCMinutes: 3, setUTCHours: 4, setUTCDate: 1, setUTCMonth: 2, setUTCFullYear: 3 };
const GETTERS = ["getFullYear", "getMonth", "getDate", "getDay", "getHours", "getMinutes", "getSeconds", "getMilliseconds", "getUTCFullYear",
  "getUTCMonth", "getUTCDate", "getUTCDay", "getUTCHours", "getUTCMinutes", "getUTCSeconds", "getUTCMilliseconds", "getTime", "valueOf",
  "getTimezoneOffset", "getYear"];
const FORMATS = ["toString", "toDateString", "toTimeString", "toUTCString", "toGMTString", "toJSON"];

// A string in V8's ISO format, of any precision, with or without a zone.
const iso = () => {
  // `-000000` is no year in V8's ISO format: its legacy parser reads it.
  const y = below(5) === 0 ? (below(2) ? "+" + pad(below(280000), 6) : "-" + pad(1 + below(280000), 6)) : pad(below(10000), 4);
  let text = y;
  const parts = below(4);
  if (parts >= 1) text += "-" + pad(1 + below(12), 2);
  if (parts >= 2) text += "-" + pad(1 + below(31), 2);
  if (parts === 3 || below(3) === 0) {
    text += pick(["T", "T", "t"]) + pad(below(25), 2) + ":" + pad(below(60), 2);
    if (below(2)) {
      text += ":" + pad(below(60), 2);
      if (below(2)) text += "." + String(below(1e6)).slice(0, 1 + below(6));
    }
    const zone = below(4);
    if (zone === 1) text += pick(["Z", "z"]);
    if (zone >= 2) text += pick(["+", "-"]) + pad(below(24), 2) + (zone === 2 ? ":" : "") + pad(below(60), 2);
  }
  return text;
};
const WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
// A string in the shape of `toString`, `toUTCString` or `toDateString`.
const shaped = () => {
  const day = pad(1 + below(31), 2), month = pick(MONTHS), weekday = pick(WEEKDAYS);
  const year = below(6) === 0 ? "-" + pad(below(300000), 4) : pad(below(below(2) ? 3000 : 300000), 4);
  const time = `${pad(below(25), 2)}:${pad(below(60), 2)}:${pad(below(60), 2)}`;
  switch (below(3)) {
    case 0: return `${weekday} ${month} ${day} ${year} ${time} GMT${pick(["+", "-"])}${pad(below(2400), 4)}${below(3) ? " (" + pick(["Coordinated Universal Time", "x", "Central European Standard Time", ""]) + ")" : ""}`;
    case 1: return `${weekday}, ${day} ${month} ${year} ${time} GMT`;
    default: return `${weekday} ${month} ${day} ${year}`;
  }
};

const construction = () => {
  switch (below(8)) {
    case 0: case 1: return `new Date(${pick(TIMES)})`;
    case 2: {
      const n = 2 + below(6);
      return `new Date(${[pick(YEARS), ...Array.from({ length: n - 1 }, () => pick(VALUES))].join(", ")})`;
    }
    case 3: return `new Date(Date.UTC(${[pick(YEARS), ...Array.from({ length: below(7) }, () => pick(VALUES))].join(", ")}))`;
    case 4: return `new Date(${JSON.stringify(iso())})`;
    case 5: return `new Date(${JSON.stringify(shaped())})`;
    case 6: return `new Date(${pick(["a", "b"])}.${pick(["toString", "toUTCString", "toDateString", "getTime"])}())`;
    default: return `new Date(${pick(["a", "b"])})`;
  }
};

const statement = () => {
  const d = pick(["a", "b"]);
  switch (below(11)) {
    case 0: case 1: case 2: {
      const [name, length] = pick(Object.entries(SETTERS));
      const n = below(length + 2);
      return `log.push(${d}.${name}(${Array.from({ length: n }, () => pick(VALUES)).join(", ")}));`;
    }
    case 3: case 4: return `log.push(${d}.${pick(GETTERS)}());`;
    case 5: return `log.push(${d}.${pick(FORMATS)}());`;
    case 6: return `try { log.push(${d}.toISOString()); } catch (e) { log.push(String(e)); }`;
    case 7: return `log.push(Date.parse(${d}.${pick(["toString", "toUTCString", "toDateString", "toJSON", "toISOString"])}()));`;
    case 8: return `log.push(${pick(["a - b", "a < b", "a >= b", "+a", "a == b", "a + 1", "`${b}`", "a * 1 === a.getTime()", "JSON.stringify({a, b: [b]})", "Math.max(a, b)", "isNaN(b)"])});`;
    case 9: return `log.push(Date.UTC(${[pick(YEARS), ...Array.from({ length: below(7) }, () => pick(VALUES))].join(", ")}));`;
    default: return `${d} = ${construction()};`;
  }
};

const run = source => {
  const logged = [];
  const log = (...args) => { logged.push("log\t" + util.format(...args)); };
  let result;
  try { result = "ok\t" + JSON.stringify(new vm.Script(source).runInNewContext({ console: { log } })); }
  catch (e) { result = "error\tUncaught\t" + String(e); }
  return normalise([...logged, result].join("\n"));
};

const mutate = text => {
  const chars = [..."0123456789 TZtz:-+.(),G aJn"];
  let out = text;
  for (let k = below(4); k > 0; k--) {
    const at = below(out.length + 1);
    switch (below(3)) {
      case 0: out = out.slice(0, at) + pick(chars) + out.slice(at + 1); break;
      case 1: out = out.slice(0, at) + out.slice(at + 1); break;
      default: out = out.slice(0, at) + pick(chars) + out.slice(at);
    }
  }
  return out;
};

const programs = [], expected = [], lines = [];
for (let p = 0; p < count; p++) {
  let src;
  if (process.argv[4] === "parse") {
    const time = new Date(eval(pick(TIMES)));
    const base = below(2) || isNaN(time) ? iso() : below(2) ? shaped() : pick([time.toISOString(), time.toString(), time.toUTCString()]);
    src = `String(Date.parse(${JSON.stringify(mutate(base))}))`;
  } else {
    src = "let log = [];\n" + `let a = ${construction().replace(/\b[ab]\./g, "new Date(0).").replace(/\(([ab])\)/g, "(0)")};\n`
      + `let b = ${construction().replace(/\bb\./g, "a.").replace(/\(b\)/g, "(a)")};\n`;
    const n = 4 + below(8);
    for (let j = 0; j < n; j++) src += statement() + "\n";
    if (below(6) === 0) src += "console.log(a, [b]);\n";
    src += "log.join(\"|\")";
  }
  const result = run(src);
  if (process.argv[4] === "batch" || process.argv[4] === "parse") { programs.push(src); expected.push(result); }
  else lines.push(JSON.stringify(src) + "\t" + JSON.stringify(result));
}
if (process.argv[4] === "batch" || process.argv[4] === "parse") {
  fs.mkdirSync(process.argv[5], { recursive: true });
  fs.writeFileSync(process.argv[5] + "/programs.txt", programs.join("\n//---\n") + "\n");
  fs.writeFileSync(process.argv[5] + "/expected.txt", expected.join("\n") + "\n");
} else process.stdout.write(lines.join("\n") + "\n");
