// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Run from the crate directory, with Node.js 24 in the UTC time zone:
//   TZ=UTC node tests/data/gen-dates.js > tests/data/dates.tsv
// Generates tests/data/dates.tsv: `Date`, its constructor in every form,
// `Date.now`, `Date.parse`, `Date.UTC`, the getters and setters (local and
// UTC), formatting, invalid dates, conversions, `JSON.stringify`,
// `console.log` and V8's errors, run by Node.js in a fresh realm each.
// Columns and the normalisation of logged stacks as in
// tests/data/gen-exceptions.js.
//
// The engine's only time zone is UTC: the script refuses to run in another
// one. V8 names the zone in `toString` in the default locale of ICU, which
// on Windows is the system's and cannot be changed from the environment;
// the name it gives UTC in that locale is replaced by the English one,
// `Coordinated Universal Time`, which ICU itself gives for `en-US`, what
// Node.js prints on a system in English. No case depends on the length of
// that name.
const util = require("util");
const vm = require("vm");

if (process.env.TZ !== "UTC" || new Date(0).getTimezoneOffset() !== 0) {
  throw new Error("run with TZ=UTC");
}
const english = new Intl.DateTimeFormat("en-US", { timeZone: "UTC", timeZoneName: "long" })
  .formatToParts(0).find(part => part.type === "timeZoneName").value;
const local = /\(([^()]*)\)$/.exec(new Date(0).toString())[1];
const normalise = text => text.split(`GMT+0000 (${local})`).join(`GMT+0000 (${english})`);

// Time values worth formatting and breaking down: the epoch, around it,
// leap days, the turn of centuries, years 0 to 99, negative years, the
// years with five and six digits, and the ends of the range.
const TIMES = [0, -1, 1, 86399999, 86400000, -86400000, 951782400000, 951868800000, 946684799999, 1078012800000,
  4107456000000, 4107542400000, -2208988800000, -2203891200001, 1592216430567, -62135596800000, -62167219200000,
  -62198755200000, -62198755200001, -60620832000000, -59011459200000, -123456789012345, 253402300799999,
  253402300800000, 3e14, 8.64e15, -8.64e15, 8.64e15 - 1, -8.64e15 + 1, -6e13, 1e12, 1234567890123];
const GETTERS = ["getFullYear", "getMonth", "getDate", "getDay", "getHours", "getMinutes", "getSeconds", "getMilliseconds",
  "getUTCFullYear", "getUTCMonth", "getUTCDate", "getUTCDay", "getUTCHours", "getUTCMinutes", "getUTCSeconds",
  "getUTCMilliseconds", "getTime", "valueOf", "getTimezoneOffset", "getYear"];
const FORMATS = ["toString", "toDateString", "toTimeString", "toUTCString", "toGMTString", "toISOString", "toJSON"];
const SETTERS = { setMilliseconds: 1, setSeconds: 2, setMinutes: 3, setHours: 4, setDate: 1, setMonth: 2, setFullYear: 3,
  setYear: 1, setTime: 1, setUTCMilliseconds: 1, setUTCSeconds: 2, setUTCMinutes: 3, setUTCHours: 4, setUTCDate: 1,
  setUTCMonth: 2, setUTCFullYear: 3 };

const cases = [
  // The constructor and its forms.
  "typeof Date", "typeof new Date()", "typeof Date()", "typeof Date(2020, 1)", "Date.length", "Date.name", "Date.prototype.constructor === Date",
  "new Date() instanceof Date", "new Date(0) instanceof Object", "Object.getPrototypeOf(new Date(0)) === Date.prototype",
  "Object.getPrototypeOf(Date.prototype) === Object.prototype", "Object.getPrototypeOf(Date) === Function.prototype", "new Date(0).constructor === Date",
  "/^[A-Z][a-z]{2} [A-Z][a-z]{2} \\d\\d \\d{4} \\d\\d:\\d\\d:\\d\\d GMT\\+0000 \\(/.test(Date())", "/^[A-Z][a-z]{2} [A-Z][a-z]{2} \\d\\d \\d{4} /.test(Date(0, 0, 0))",
  "let c = 0; Date({valueOf() { c++; return 1; }}); c",
  "new Date(0).getTime()", "new Date(-0).getTime()", "1 / new Date(-0).getTime()", "1 / new Date(-0.5).getTime()", "new Date(1.7).getTime()",
  "new Date(-1.7).getTime()", "new Date(8.64e15).getTime()", "new Date(8.64e15 + 1).getTime()", "new Date(-8.64e15).getTime()", "new Date(-8.64e15 - 1).getTime()",
  "new Date(8.64e15 + 0.5).getTime()", "new Date(1e81).getTime()", "new Date(Infinity).getTime()", "new Date(-Infinity).getTime()", "new Date(NaN).getTime()",
  "new Date(undefined).getTime()", "new Date(null).getTime()", "new Date(true).getTime()", "new Date(false).getTime()", "new Date('').getTime()",
  "new Date([2020]).getTime()", "new Date(['2020-01-01']).getTime()", "new Date([]).getTime()", "new Date({}).getTime()", "new Date(new Date(5)).getTime()",
  "new Date(new Date(NaN)).getTime()", "let d = new Date(5); d.valueOf = () => 7; new Date(d).getTime()", "let d = new Date(5); d.toString = () => '2020'; new Date(d).getTime()",
  "new Date({valueOf() { return 5; }, toString() { return '2020'; }}).getTime()", "new Date({toString() { return '2020-06-15'; }}).getTime()",
  "new Date({valueOf() { return '1970-01-02'; }}).getTime()", "new Date({valueOf() { return {}; }, toString() { return '1970'; }}).getTime()",
  "new Date({valueOf() { return {}; }, toString() { return {}; }})", "new Date({valueOf() { throw new Error('v'); }})", "new Date('0005').getTime()", "new Date('+000005').getTime()",
  "new Date(2020, 0).getTime()", "new Date(2020, 0, 1).getTime()", "new Date(2020, 0, 1, 1).getTime()", "new Date(2020, 0, 1, 1, 2).getTime()",
  "new Date(2020, 0, 1, 1, 2, 3).getTime()", "new Date(2020, 0, 1, 1, 2, 3, 4).getTime()", "new Date(2020, 0, 1, 1, 2, 3, 4, 5).getTime()",
  "let c = []; new Date(2020, 0, 1, 1, 2, 3, 4, {valueOf() { c.push('x'); return 1; }}); c.length",
  "let c = []; new Date({valueOf() { c.push('y'); return 2020; }}, {valueOf() { c.push('m'); return 1; }}, {valueOf() { c.push('d'); return 3; }}).getTime() + c.join()",
  "let c = []; new Date(NaN, {valueOf() { c.push('m'); return 1; }}).getTime() + c.join()",
  "new Date(99, 0).getFullYear()", "new Date(0, 0).getFullYear()", "new Date(100, 0).getFullYear()", "new Date(-1, 0).getFullYear()", "new Date(99.9, 0).getFullYear()",
  "new Date(-0.5, 0).getFullYear()", "new Date(-0.9, 0).getFullYear()", "new Date(2020.9, 0.9, 1.9).getTime()", "new Date(2020, 12).getTime()", "new Date(2020, -1).getTime()",
  "new Date(2020, 0, 0).getTime()", "new Date(2020, 0, 32).getTime()", "new Date(2020, 1, 30).getTime()", "new Date(2021, 1, 29).getTime()", "new Date(2020, 0, 1, 24).getTime()",
  "new Date(2020, 0, 1, -1).getTime()", "new Date(2020, 0, 1, 0, 0, 0, -1).getTime()", "new Date(2020, 0, 1, 0, 0, 0, 1e10).getTime()", "new Date(2020, NaN).getTime()",
  "new Date(2020, 0, Infinity).getTime()", "new Date('2020', '5', '15').getTime()", "new Date(2020, [5]).getTime()", "new Date(2020, null, null).getTime()", "new Date(2020, undefined).getTime()",
  "new Date(275760, 8, 13).getTime()", "new Date(275760, 8, 13, 0, 0, 0, 1).getTime()", "new Date(-271821, 3, 20).getTime()", "new Date(-271821, 3, 19, 23, 59, 59, 999).getTime()",
  "new Date(-271821, 3, 19, 24).getTime()", "new Date(275760, 8, 12, 24).getTime()",
  // Date.UTC and the bounds of V8's MakeDay.
  "Date.UTC()", "Date.UTC(2020)", "Date.UTC(2020, 5)", "Date.UTC(2020, 5, 15, 10, 20, 30, 567)", "Date.UTC(2020, 5, 15, 10, 20, 30, 567, 1)", "Date.UTC(99)", "Date.UTC(100)",
  "Date.UTC(-1)", "Date.UTC(-0.5)", "Date.UTC(99.9)", "Date.UTC(Infinity)", "Date.UTC(2000, Infinity)", "Date.UTC(2000, 0, 1, 0, 0, 0, Infinity)", "Date.UTC(NaN)",
  "Date.UTC(undefined)", "Date.UTC(null)", "Date.UTC('2020')", "Date.UTC(1e6 + 1, -12e6)", "Date.UTC(500000, -5976360)", "Date.UTC(835303, -1e7)", "Date.UTC(835303, -1e7 + 0.5)",
  "Date.UTC(835303, -1e7 - 0.5)", "Date.UTC(-831363, 1e7)", "Date.UTC(-831363, 1e7 + 0.5)", "Date.UTC(1970, 0, 1e8)", "Date.UTC(1970, 0, 1e8 + 1)", "Date.UTC(1970, 0, 1e8 + 2)",
  "Date.UTC(1970, 0, -1e8 + 1)", "Date.UTC(1970, 0, -1e8)", "Date.UTC(1970, 0, 1, 0, 0, 0, 8.64e15)", "Date.UTC(1970, 0, 1, 0, 0, 0, 8.64e15 + 1)", "Date.UTC(1970, 0, 1, 0, 0, 0, -0.9)",
  "1 / Date.UTC(1970, 0, 1, 0, 0, 0, -0.9)", "Date.UTC(1970, 0, 1, 1e17, -6e18)", "Date.UTC(1970, 0, 1, 1e300, -1e300)", "Date.UTC(1970, 0, 1, 2.4e12)",
  "Date.UTC(1970, 0, 1, 0, 0, 1e16, -1e19)", "Date.UTC(1970, 0, 1e8 + 1, -24)", "Date.UTC(275760, 8, 13, 24)", "Date.UTC(1970, 0, 1, 0, 0, 0.9999)",
  "let c = []; Date.UTC({valueOf() { c.push(1); return 2000; }}, {valueOf() { c.push(2); return NaN; }}, {valueOf() { c.push(3); return 1; }}); c.join()",
  // Date.now and new Date() read the same clock.
  "typeof Date.now()", "Number.isInteger(Date.now())", "Date.now() > 1.7e12", "let a = Date.now(); let b = Date.now(); b >= a", "Math.abs(new Date().getTime() - Date.now()) < 1000",
  "Date.now.length", "Date.parse.length", "Date.UTC.length", "Date.now.name", "Date.UTC.name",
  // Properties.
  "Object.getOwnPropertyNames(Date.prototype).join()", "Date.prototype.toGMTString === Date.prototype.toUTCString", "Date.prototype.toGMTString.name",
  "Object.prototype.toString.call(new Date(0))", "Object.prototype.toString.call(Date.prototype)", "Object.prototype.toString.call(Date)", "Object.keys(new Date(0)).length",
  "let d = new Date(0); d.x = 1; Object.keys(d).join()", "JSON.stringify(Object.entries(new Date(0)))", "'getTime' in new Date(0)", "new Date(0).hasOwnProperty('getTime')",
  "Date.prototype.hasOwnProperty('getTime')", "Date.prototype.getTime.name", "new Date(0) === new Date(0)", "new Date(0) == new Date(0)",
  "let d = new Date(0); d === d", "Object.create(Date.prototype) instanceof Date", "Object.prototype.toString.call(Object.create(Date.prototype))",
  // Parsing: the ISO format and V8's extensions of it.
  "Date.parse()", "Date.parse(undefined)", "Date.parse(null)", "Date.parse(2020)", "Date.parse({toString() { return '2020-06'; }})",
  // Formatting of invalid dates.
  "String(new Date(NaN))", "new Date(NaN).toString()", "new Date(NaN).toDateString()", "new Date(NaN).toTimeString()", "new Date(NaN).toUTCString()", "new Date(NaN).toGMTString()",
  "new Date(NaN).toISOString()", "new Date(NaN).toJSON()", "new Date(NaN) + ''", "new Date(NaN).getTime()", "isNaN(new Date(NaN))", "isNaN(new Date(0))", "isFinite(new Date(0))",
  // Conversions.
  "+new Date(5)", "-new Date(5)", "new Date(5) - 1", "new Date(5) * 2", "new Date(5) / 5", "new Date(5) % 3", "new Date(5) ** 1", "new Date(5) | 0", "~new Date(5)",
  "new Date(0) + 1", "1 + new Date(0)", "new Date(0) + new Date(1)", "`${new Date(0)}`", "`${new Date(NaN)}`", "String(new Date(0))", "'' + new Date(1e12)",
  "Number(new Date(9))", "Number(new Date(NaN))", "new Date(5) > new Date(3)", "new Date(5) < new Date(3)", "new Date(5) >= new Date(5)", "new Date(5) <= 4",
  "new Date(5) == 5", "new Date(0) == new Date(0).toString()", "new Date(0) != 'x'", "new Date(5) == '5'", "new Date(0) < 'a'", "new Date(0) > '1'",
  "[new Date(0)].join()", "[new Date(0), new Date(NaN)].join('|')", "[new Date(0)].toString()", "String([new Date(0), [new Date(1)]])",
  "let o = {}; o[new Date(0)] = 1; Object.keys(o)[0] === String(new Date(0))", "(new Date(0)) in {}", "Math.max(new Date(5), new Date(7))", "Math.min(new Date(5), 3)",
  "Math.max(new Date(NaN), 1)", "Math.floor(new Date(5))",
  "let c = []; let r = Math.max({valueOf() { c.push(1); return 1; }}, {valueOf() { c.push(2); return NaN; }}, {valueOf() { c.push(3); return 3; }}); c.join() + r",
  "let c = []; Math.atan2({valueOf() { c.push('y'); return 1; }}, {valueOf() { c.push('x'); return 1; }}); c.join()",
  "let c = []; Math.abs({valueOf() { c.push(1); return -2; }}, {valueOf() { c.push(2); return 1; }}) + c.join()", "Math.hypot()", "Math.max()", "Math.min([2], '1')",
  "Math.pow({valueOf() { return 2; }}, {toString() { return '10'; }})", "isNaN({valueOf() { return 1; }})", "isFinite({toString() { return 'x'; }})", "isNaN([])",
  "Math.max({valueOf() { throw new Error('v'); }}, 1)", "Math.abs(new Date(-5))", "Math.pow(new Date(2), new Date(3))", "Math.hypot(new Date(3), new Date(4))",
  "let d = new Date(5); d.toString = () => '2020'; String(d)", "let d = new Date(5); d.toString = () => '2020'; d + 1", "let d = new Date(5); d.valueOf = () => 1; d + 1 === String(d) + '1'",
  "let d = new Date(5); d.valueOf = () => 1; d - 1", "let d = new Date(5); d.valueOf = () => 1; d < 2", "let d = new Date(5); d.toString = () => ({}); d + 1",
  "let d = new Date(5); d.toString = () => ({}); d.valueOf = () => ({}); d + 1", "let d = new Date(5); d.valueOf = () => ({}); +d",
  "let d = new Date(5); d.valueOf = () => 'x'; `${d}` === d.toString()", "let d = new Date(5); d.toString = () => 9; d + 1",
  "String(Object.create(Date.prototype))", "Object.create(Date.prototype) + 1", "+Object.create(Date.prototype)", "String(Date.prototype)", "Date.prototype + ''",
  "String(Object.create(new Date(5)))", "let o = Object.create(Date.prototype); o.toString = () => 'own'; o + 1", "let o = {__proto__: Date.prototype, valueOf() { return 4; }}; o * 2",
  "let o = {__proto__: Date.prototype, toString() { return 's'; }, valueOf() { return 4; }}; [o + 1, o * 2].join()",
  "function F() {} F.prototype = Date.prototype; let f = new F(); typeof f.getTime", "function F() {} F.prototype = Date.prototype; String(new F())",
  "Boolean(new Date(NaN))", "!new Date(0)", "new Date(0) ? 1 : 2", "typeof (new Date(0) + 1)", "typeof (new Date(0) - 1)",
  // JSON.
  "JSON.stringify(new Date(0))", "JSON.stringify(new Date(NaN))", "JSON.stringify({d: new Date(0), n: new Date(NaN)})", "JSON.stringify([new Date(1e12), new Date(-1)])",
  "JSON.stringify({d: new Date(0)}, null, 2)", "JSON.stringify({d: new Date(0)}, (k, v) => typeof v)", "JSON.stringify(new Date(8.64e15))", "JSON.stringify(new Date(-8.64e15))",
  "let d = new Date(0); d.toJSON = () => 'own'; JSON.stringify(d)", "let d = new Date(0); d.toISOString = () => 'iso'; JSON.stringify(d)",
  "let d = new Date(0); d.valueOf = () => Infinity; JSON.stringify(d)", "let d = new Date(0); d.valueOf = () => 'x'; JSON.stringify(d)", "let d = new Date(0); d.x = 1; JSON.stringify(d)",
  "JSON.stringify(Object.create(Date.prototype))", "JSON.parse(JSON.stringify({d: new Date(1e12)})).d", "new Date(JSON.parse(JSON.stringify(new Date(123456)))).getTime()",
  "new Date(0).toJSON()", "new Date(0).toJSON(1, 2)", "Date.prototype.toJSON.call({toISOString() { return 5; }})", "Date.prototype.toJSON.call({valueOf() { return Infinity; }})",
  "Date.prototype.toJSON.call({valueOf() { return NaN; }, toISOString() { return 1; }})", "Date.prototype.toJSON.call({valueOf() { return 'x'; }, toISOString() { return 'iso'; }})",
  "Date.prototype.toJSON.call({toISOString() { return this.v; }, v: 3})", "Date.prototype.toJSON.call({})", "Date.prototype.toJSON.call(5)", "Date.prototype.toJSON.call('x')",
  "Date.prototype.toJSON.call(null)", "Date.prototype.toJSON.call(undefined)", "Date.prototype.toJSON.call({toISOString: 5})", "Date.prototype.toJSON.call([1])",
  // Errors.
  "new Date(NaN).toISOString()", "new Date(8.64e15 + 1).toISOString()", "Date.prototype.toISOString.call(new Date(NaN))", "new Date.prototype.getTime()", "new Date.now()",
  "new Date.UTC()", "new Date.parse('')", "new (new Date(0).getTime)()", "Date.prototype.getTime()", "Date.prototype.valueOf()", "Date.prototype.toString()",
  "let g = new Date(0).getTime; g()", "let s = new Date(0).setTime; s(5)", "Date.prototype.getTime.call(5)", "Date.prototype.getTime.call('x')", "Date.prototype.getTime.call(null)",
  "Date.prototype.getTime.call(undefined)", "Date.prototype.getTime.call(new Map())", "Date.prototype.getTime.call(Object.create(new Date(5)))", "Date.prototype.getTime.call(Date.prototype)",
  "Date.prototype.toString.call(function f() {})", "Date.prototype.toString.call('abc')", "Date.prototype.toString.call(null)", "Date.prototype.toString.call(undefined)",
  "Date.prototype.toString.call([1, 2])", "Date.prototype.toString.call(new Error('x'))", "Date.prototype.toString.call(Object.create(null))", "Date.prototype.toGMTString.call(5)",
  "Date.prototype.setTime.call(Date.prototype, 1)", "Date.prototype.toUTCString.call(true)", "Date.prototype.toDateString.call(new Set())",
  "Date.prototype.setHours.call({}, {valueOf() { throw new Error('never'); }})", "Map.prototype.get.call(new Date(0), 1)", "Set.prototype.add.call(new Date(NaN), 1)",
  "let d = new Date(0); d.setTime({valueOf() { throw new TypeError('in valueOf'); }})", "let d = new Date(0); try { d.setHours({valueOf() { throw 1; }}); } catch (e) {} d.getTime()",
  "'use strict'; let d = new Date(0); Object.defineProperty(d, 'x', {value: 1}); d.x = 2",
  // Setters: overflow, missing and extra arguments, NaN, invalid dates.
  "let d = new Date(0); d.setMonth(13); d.toISOString()", "let d = new Date(0); d.setMonth(-1); d.toISOString()", "let d = new Date(0); d.setMonth(-13); d.toISOString()",
  "let d = new Date(0); d.setDate(0); d.toISOString()", "let d = new Date(0); d.setDate(-1); d.toISOString()", "let d = new Date(0); d.setDate(32); d.toISOString()",
  "let d = new Date(0); d.setDate(400); d.toISOString()", "let d = new Date(Date.UTC(2020, 0, 31)); d.setMonth(1); d.toISOString()",
  "let d = new Date(Date.UTC(2020, 1, 29)); d.setFullYear(2021); d.toISOString()", "let d = new Date(Date.UTC(2020, 1, 29)); d.setFullYear(2024); d.toISOString()",
  "let d = new Date(Date.UTC(2020, 1, 29)); d.setUTCFullYear(1900); d.toISOString()", "let d = new Date(Date.UTC(2000, 1, 29)); d.setFullYear(2100); d.toISOString()",
  "let d = new Date(0); d.setHours(25); d.toISOString()", "let d = new Date(0); d.setHours(-1); d.toISOString()", "let d = new Date(0); d.setMinutes(90); d.toISOString()",
  "let d = new Date(0); d.setSeconds(-1); d.toISOString()", "let d = new Date(0); d.setMilliseconds(1000); d.toISOString()", "let d = new Date(0); d.setMilliseconds(-1); d.toISOString()",
  "let d = new Date(0); d.setHours(1, 2, 3, 4); d.toISOString()", "let d = new Date(0); d.setHours(1, 2); d.toISOString()", "let d = new Date(1234567890123); d.setHours(1); d.toISOString()",
  "let d = new Date(1234567890123); d.setMinutes(1); d.toISOString()", "let d = new Date(1234567890123); d.setSeconds(1); d.toISOString()",
  "let d = new Date(1234567890123); d.setMinutes(1, 2, 3); d.toISOString()", "let d = new Date(1234567890123); d.setSeconds(1, 2); d.toISOString()",
  "let d = new Date(1234567890123); d.setMonth(1, 2); d.toISOString()", "let d = new Date(1234567890123); d.setFullYear(1, 2, 3); d.toISOString()",
  "let d = new Date(1234567890123); d.setFullYear(1, 2, 3, 4); d.toISOString()", "let d = new Date(1234567890123); d.setHours(1, 2, 3, 4, 5); d.toISOString()",
  "let d = new Date(0); d.setHours(); d.getTime()", "let d = new Date(0); d.setHours(undefined); d.getTime()", "let d = new Date(0); d.setHours(1, undefined); d.getTime()",
  "let d = new Date(0); d.setHours(NaN); d.getTime()", "let d = new Date(0); d.setMonth(Infinity); d.getTime()", "let d = new Date(0); d.setDate('3'); d.getTime()",
  "let d = new Date(0); d.setDate(null); d.getTime()", "let d = new Date(0); d.setMonth([2]); d.getTime()", "let d = new Date(0); d.setTime(); d.getTime()",
  "let d = new Date(0); d.setTime('5'); d.getTime()", "let d = new Date(0); d.setTime(8.64e15 + 1); d.getTime()", "let d = new Date(0); d.setTime(-0.5); 1 / d.getTime()",
  "let d = new Date(0); d.setTime(1.9); d.getTime()", "let d = new Date(0); let r = d.setTime(7); r + ':' + d.getTime()", "let d = new Date(0); d.setMonth(1) === d.getTime()",
  "let d = new Date(NaN); d.setHours(1); d.getTime()", "let d = new Date(NaN); d.setDate(1)", "let d = new Date(NaN); d.setMonth(1)", "let d = new Date(NaN); d.setMilliseconds(1)",
  "let d = new Date(NaN); d.setFullYear(2020)", "let d = new Date(NaN); d.setFullYear(2020, 5)", "let d = new Date(NaN); d.setFullYear(2020, 5, 15)", "let d = new Date(NaN); d.setUTCFullYear(2020)",
  "let d = new Date(NaN); d.setYear(99)", "let d = new Date(NaN); d.setYear(2020)", "let d = new Date(NaN); d.setTime(5)", "let d = new Date(NaN); d.setUTCHours(1)",
  "let d = new Date(0); d.setFullYear(NaN); d.getTime()", "let d = new Date(0); d.setFullYear(2020, NaN); d.getTime()", "let d = new Date(0); d.setYear(NaN); d.getTime()",
  "let d = new Date(0); d.setYear(99); d.toISOString()", "let d = new Date(0); d.setYear(100); d.toISOString()", "let d = new Date(0); d.setYear(-1); d.toISOString()",
  "let d = new Date(0); d.setYear(99.5); d.toISOString()", "let d = new Date(0); d.setYear('5'); d.toISOString()", "let d = new Date(0); d.setFullYear(99); d.toISOString()",
  "let d = new Date(0); d.setFullYear(0); d.toISOString()", "let d = new Date(0); d.setFullYear(-1); d.toISOString()", "let d = new Date(0); d.setFullYear(275760, 8, 13); d.getTime()",
  "let d = new Date(1); d.setFullYear(275760, 8, 13); d.getTime()", "let d = new Date(0); d.setUTCFullYear(-271821, 3, 19); d.getTime()", "let d = new Date(0); d.setUTCDate(1e9); d.getTime()",
  "let d = new Date(0); d.setUTCMonth(1e7 + 1); d.getTime()", "let d = new Date(0); d.setUTCHours(1e20, -1e20); d.getTime()", "let d = new Date(8.64e15); d.setUTCMilliseconds(1); d.getTime()",
  "let d = new Date(-8.64e15); d.setUTCMilliseconds(-1); d.getTime()", "let d = new Date(0); d.setUTCSeconds(59, 999); d.toISOString()", "let d = new Date(0); d.setUTCMinutes(59, 59, 999); d.toISOString()",
  "let d = new Date(0); d.setUTCHours(23, 59, 59, 999); d.toISOString()", "let d = new Date(0); d.setUTCDate(31); d.toISOString()", "let d = new Date(0); d.setUTCMonth(11, 31); d.toISOString()",
  "let d = new Date(-1); d.setUTCMilliseconds(5); d.toISOString()", "let d = new Date(-62198755200000); d.setUTCMonth(1, 29); d.toISOString()",
  "let d = new Date(-62198755200000); d.setUTCFullYear(-4, 1, 29); d.toISOString()", "let d = new Date(0); d.setHours(0.9, 0.9, 0.9, 0.9); d.getTime()",
  "let d = new Date(0); d.setHours(-0.9); 1 / d.getTime()",
  // The order of conversions and of reading the date, which V8 has its own.
  "let d = new Date(0); let c = []; d.setFullYear({valueOf() { c.push('y'); d.setTime(1e12); return 2000; }}, {valueOf() { c.push('m'); return 1; }}); c.join() + ' ' + d.toISOString()",
  "let d = new Date(0); d.setMonth({valueOf() { d.setTime(1e12); return 3; }}); d.toISOString()", "let d = new Date(NaN); let c = 0; d.setHours(1, {valueOf() { c++; return 1; }}); c",
  "let d = new Date(NaN); let c = 0; d.setMonth(1, {valueOf() { c++; return 1; }}); c", "let d = new Date(0); let r; try { d.setMinutes(1, {valueOf() { throw 'second'; }}); } catch (e) { r = e; } r + d.getTime()",
  "let d = new Date(0); d.setTime({valueOf() { d.setTime(99); return 5; }}); d.getTime()", "let d = new Date(5); d.setDate({valueOf() { d.setTime(NaN); return 2; }}); d.getTime()",
  "let d = new Date(NaN); d.setDate({valueOf() { d.setTime(0); return 2; }}); d.getTime()", "let d = new Date(NaN); d.setUTCHours({valueOf() { return 2; }}, {valueOf() { d.setTime(0); return 3; }})",
  "let d = new Date(NaN); d.setHours({valueOf() { return 2; }}, {valueOf() { d.setTime(0); return 3; }})", "let d = new Date(0); d.setYear({valueOf() { d.setTime(1e12); return 5; }}); d.toISOString()",
  // Two-digit years, year 0, leap years, extremes.
  "new Date('0050-01-01').getUTCFullYear()", "new Date(Date.UTC(50, 0)).getUTCFullYear()", "let d = new Date(0); d.setUTCFullYear(50); d.getUTCFullYear()", "new Date(-62167219200000).getUTCFullYear()",
  "new Date(Date.UTC(1900, 1, 29)).getUTCDate()", "new Date(Date.UTC(2000, 1, 29)).getUTCDate()", "new Date(Date.UTC(2100, 1, 29)).getUTCMonth()", "new Date(Date.UTC(2004, 1, 29)).getUTCMonth()",
  "new Date(Date.UTC(-4, 1, 29)).getUTCMonth()", "new Date(Date.UTC(-100, 1, 29)).getUTCMonth()", "new Date(Date.UTC(-400, 1, 29)).getUTCMonth()", "new Date(Date.UTC(0, 1, 29)).getUTCDate()",
  "let d = new Date(0); d.setUTCFullYear(0, 1, 29); d.getUTCDate()", "new Date(8.64e15).getUTCDay()", "new Date(-8.64e15).getUTCDay()", "new Date(-1).getUTCDay()",
  // console.log.
  "console.log(new Date(0))", "console.log(new Date(NaN))", "console.log([new Date(0), new Date(NaN)])", "console.log({d: new Date(0)})", "console.log({a: {b: {c: {d: new Date(0)}}}})",
  "console.log({a: {b: {c: new Date(0)}}})", "let d = new Date(0); d.x = 1; console.log(d)", "let d = new Date(0); d.x = 1; console.log({a: {b: {c: d}}})",
  "let d = new Date(NaN); d.y = 2; console.log({a: {b: {c: d}}})", "let d = new Date(0); d.self = d; console.log(d)", "let d = new Date(0); d.constructor = Object; console.log(d)",
  "let d = new Date(0); Object.defineProperty(d, 'h', {value: 1}); console.log(d)", "console.log(Date.prototype)", "console.log(Date)", "console.log(Object.create(Date.prototype))",
  "console.log(new Date(8.64e15), new Date(-8.64e15))", "console.log([0, 1, 2, 3, 4, 5, 6].map((t) => new Date(t)))", "console.log(new Map([[new Date(0), new Date(1)]]))",
  "console.log(new Set([new Date(-1)]))", "console.log('%s', new Date(0))", "console.log('%d', new Date(5))", "console.log('%i', new Date(5))", "console.log('%f', new Date(5))",
  "console.log('%j', new Date(5))", "console.log('%j', new Date(NaN))", "console.log('%o', new Date(5))", "console.log('%O', new Date(5))", "console.log('%d', new Date(NaN))",
  "console.log('%s and %s', new Date(0), new Date(NaN))", "console.log('%c%s', 'color: red', new Date(0))", "let d = new Date(0); d.x = 1; console.log('%O', d)",
  "console.log({dates: [new Date(0), new Date(1e12)], label: 'x'.repeat(30)})", "console.log({a: new Date(0), b: new Date(1), c: new Date(2), d: new Date(3)})",
  "function F() {} F.prototype = Date.prototype; let d = new Date(0); d.constructor = F; console.log(d)", "console.log(String(new Date(0)))", "console.log(new Date(0).toString())",
];
// Every format and every getter of the time values above.
for (const t of TIMES) {
  cases.push(`let d = new Date(${t}); [${FORMATS.map(f => `d.${f}()`).join(", ")}].join(" | ")`);
  cases.push(`let d = new Date(${t}); [${GETTERS.map(g => `d.${g}()`).join(", ")}].join()`);
}
// Every setter, on a valid and an invalid date, given arguments that log
// their conversion and set the date to a time of their own, and on a
// receiver that is not a date.
for (const [name, length] of Object.entries(SETTERS)) {
  for (const start of ["0", "NaN"]) {
    const args = Array.from({ length }, (_, i) => `{valueOf() { log.push(${i}); d.setTime(Date.UTC(${2001 + i}, ${i}, ${10 + i}, ${i}, ${10 + i}, ${20 + i}, ${100 + i})); return ${1 + i}; }}`);
    cases.push(`let d = new Date(${start}); let log = []; let r = d.${name}(${args.join(", ")}); log.join() + ' ' + r + ' ' + d.getTime()`);
  }
  cases.push(`let d = new Date(NaN); let log = []; d.${name}(${Array.from({ length: length + 1 }, (_, i) => `{valueOf() { log.push(${i}); return ${i + 1}; }}`).join(", ")}); log.join() + ' ' + d.getTime()`);
  cases.push(`Date.prototype.${name}.call({}, 1)`);
  cases.push(`Date.prototype.${name}.length`);
}
for (const name of [...GETTERS, ...FORMATS.filter(f => f !== "toJSON")]) cases.push(`Date.prototype.${name}.call({})`);
for (const name of [...GETTERS, ...FORMATS]) cases.push(`Date.prototype.${name}.length + ':' + Date.prototype.${name}.name`);
// Strings V8 reads, in the ISO format or in the shapes of toString,
// toUTCString and toDateString, and strings that give NaN without its
// legacy parser.
const STRINGS = ["2020", "2020-06", "2020-06-15", "2020-06-15T10:20", "2020-06-15T10:20:30", "2020-06-15T10:20:30.5", "2020-06-15T10:20:30.56",
  "2020-06-15T10:20:30.567", "2020-06-15T10:20:30.5678", "2020-06-15T10:20:30.0001234567891", "2020-06-15T10:20:30.000", "2020-06-15T10:20Z", "2020-06-15T10:20:30Z",
  "2020-06-15T10:20:30+01:00", "2020-06-15T10:20:30-01:30", "2020-06-15T10:20:30+0100", "2020-06-15T10:20:30+01", "2020-06-15T10:20:30+1:00", "2020-06-15T10:20:30+24:00",
  "2020-06-15T10:20:30+23:59", "2020-06-15T10:20:30+2400", "2020-06-15T10:20:30+0060", "2020-06-15t10:20z", "2020-06-15T24:00", "2020-06-15T24:00:00.000", "2020-06-15T24:00:01",
  "2020-06-15T24:01", "2020-06-15T25:00", "2020-06-15T10:60", "2020-06-15T10:20:60", "2020-06-15T1:20", "2020-06-15T10", "2020-06-15T10:", "2020-06-15T", "2020-06-15T10:20:30.",
  "2020-06-15T10:20:30.Z", "2020-06-15T10:20:30Zx", "2020-06-15T10:20 ", "2020-06-15T10:20:30ZZ", "2020-06-15T10:20:30UTC", "2020T10:20", "2020-06T10:20", "+002020-06-15",
  "-002020-06-15", "+000000-06-15", "-271821-04-20", "-271821-04-19", "-271821-04-19T23:59:59.999Z", "-271821-04-20T00:00:00.000+01:00", "+275760-09-13",
  "+275760-09-13T00:00:00.001Z", "+275760-09-13T00:00:00.000-00:01", "+275760-09-13T00:00", "-271821-04-20T00:00", "2020-02-30", "2020-02-31", "2021-02-29", "2020-04-31",
  "2020-06-15T10:20:30.000-00:00", "2020-06-15T10:20:30.999999999999", "2020-06-15T24:00:00.0000000001", "2020-06-15T10:20:30.1234567890", "2020-06-15T10:20:30.000000000000001",
  "0000-01-01", "0001-01-01", "0049-01-01", "0050-06-15T00:00", "2020-06-15T10:20:30+01:00:00", "2020-06-15T10:20\u00a0", "2020-06-15T\u00a010:20", "2020-06-15T10:20(x)",
  "2020-06-15T10:20:30.5+05:30", "1970-01-01T00:00:00.000Z", "1969-12-31T23:59:59.999Z", "2020-06-15T00:00:00\u2028", "2020-06-15T00:00:00\t",
  "Thu Jan 01 1970 00:00:00 GMT+0000 (Coordinated Universal Time)", "Thu Jan 01 1970 00:00:00 GMT+0130 (x)", "Thu Jan 01 1970 00:00:00 GMT-0130 (x)",
  "Thu Jan 01 1970 00:00:00 GMT+0099 (x)", "Thu Jan 01 1970 24:00:00 GMT+0000 (x)", "Thu Jan 01 1970 24:00:01 GMT+0000 (x)", "Thu Jan 01 1970 25:00:00 GMT+0000 (x)",
  "Thu Jan 01 1970 10:60:00 GMT+0000 (x)", "Thu Jan 01 0049 00:00:00 GMT+0000 (x)", "Thu Jan 01 0050 00:00:00 GMT+0000 (x)", "Thu Jan 01 0099 00:00:00 GMT+0000 (x)",
  "Thu Jan 01 0100 00:00:00 GMT+0000 (x)", "Thu Jan 01 0000 00:00:00 GMT+0000 (x)", "Mon Feb 31 2021 00:00:00 GMT+0000 (x)", "Sat Sep 13 275760 00:00:00 GMT+0000 (x)",
  "Sat Sep 13 275760 00:00:00 GMT-0001 (x)", "Fri Jan 01 -0001 00:00:00 GMT+0000 (x)", "Thu Jan 01 1234567890 00:00:00 GMT+0000 (x)", "Thu Jan 01 001970 00:00:00 GMT+0000 (x)",
  "Thu Jan 01 1970 00:00:00 GMT+0000", "Mon Jan 01 1970 00:00:00 GMT+0000 (x)", "Thu Dec 31 2020 23:59:59 GMT+1400 (Line Islands Time)", "Thu Jan 01 1970 00:00:00 GMT+0000 ()",
  "Thu, 01 Jan 1970 00:00:00 GMT", "Thu, 31 Dec 0049 23:59:59 GMT", "Tue, 20 Apr -271821 00:00:00 GMT", "Sat, 13 Sep 275760 00:00:00 GMT", "Sat, 13 Sep 275760 00:00:01 GMT",
  "Wed, 29 Feb 2023 12:00:00 GMT", "Thu, 01 Jan 1970 24:00:00 GMT", "Thu Jan 01 1970", "Thu Jan 01 0050", "Fri Jan 01 -0001", "Sun Feb 29 2032", "Sat Sep 13 275760", "Sun Sep 14 275760",
  "", "   ", "foo", "Invalid Date", "(2020)", "Jan", "T", "Z", "\u00e9t\u00e9", "Tue, Jan"];
for (const s of STRINGS) cases.push(`Date.parse(${JSON.stringify(s)})`);
for (const t of TIMES) {
  for (const f of ["toString", "toUTCString", "toISOString", "toDateString"]) cases.push(`let d = new Date(${t}); Date.parse(d.${f}())`);
}
cases.push("new Date('2020-06-15T10:20:30Z').getTime()", "new Date('Thu, 01 Jan 1970 00:00:00 GMT').getTime()", "new Date(String(new Date(1e12))).getTime()",
  "new Date(new Date(1e12).toUTCString()).getTime()", "new Date(new Date(123456789).toISOString()).getTime()", "new Date('Invalid Date').getTime()");
// Symbols: converting one to a number or a string throws V8's TypeError,
// after the arguments before it and before those after it; a symbol
// receiver is named in the errors; Date.prototype has no
// `Symbol.toStringTag`, and `Symbol.prototype[Symbol.toPrimitive]` throws
// for an object inheriting from it.
cases.push("Math.abs(Symbol())", "Math.max(1, Symbol('m'))", "Math.abs({valueOf() { return Symbol(); }})", "isNaN(Symbol())", "isFinite(Symbol.for('k'))",
  "let log = []; try { Math.min({valueOf() { log.push('a'); return 1; }}, Symbol(), {valueOf() { log.push('c'); return 3; }}); } catch (e) { log.push(String(e)); } log.join()",
  "new Date(Symbol())", "new Date({valueOf() { return Symbol(); }})", "Date.UTC(2020, 0, Symbol())", "Date.parse(Symbol())", "new Date(0).setTime(Symbol())",
  "let log = []; try { new Date({valueOf() { log.push(0); return 1; }}, Symbol(), {valueOf() { log.push(2); return 1; }}); } catch (e) { log.push(String(e)); } log.join()",
  "let d = new Date(0); let r; try { d.setUTCFullYear(2020, Symbol()); } catch (e) { r = String(e); } r + ' ' + d.getTime()",
  "Date.prototype.setHours.call(Symbol.for('k'))", "Date.prototype.toISOString.call(Symbol.iterator)", "Date.prototype.getTime.call(Symbol())",
  "Date.prototype.toJSON.call(Symbol())", "new Date(0) + Symbol()", "new Date(Symbol.prototype)", "isNaN(Object.create(Symbol.prototype))",
  "[Date.prototype[Symbol.toStringTag], new Date(0)[Symbol.iterator], Date[Symbol.species], Symbol.toStringTag in new Date(0)].join()",
  "let s = Symbol('k'); let d = new Date(5); d[s] = 1; [d[s], Object.getOwnPropertySymbols(d).length, JSON.stringify(d)].join()",
  "let s = Symbol('k'); let d = new Date(5); d[s] = 1; console.log('%d %j', d, d)");

const render = v => Array.isArray(v) ? "[" + v.map(renderValue).join(", ") + "]"
  : "{" + Object.entries(v).map(([k, x]) => (/^[A-Za-z0-9_$]+$/.test(k) ? k : JSON.stringify(k)) + ": " + renderValue(x)).join(", ") + "}";
const renderFunction = f => f.name ? `[Function: ${f.name}]` : "[Function (anonymous)]";
const renderValue = x => typeof x === "string" ? JSON.stringify(x) : typeof x === "function" ? renderFunction(x) : (x !== null && typeof x === "object" ? render(x) : String(x));
const show = v => typeof v === "string" ? JSON.stringify(v) : typeof v === "function" ? renderFunction(v) : (v !== null && typeof v === "object" ? render(v) : String(v));
const lines = [];
for (const source of cases) {
  const logged = [];
  const log = (...args) => { logged.push("log\t" + normalise(util.format(...args).replace(/(\n( *)at (?:[^\n()]* \([^\n()]*\)|[^\n ]*:\d+:\d+))+/g, (_, frame, indent) => "\n" + indent + "at <anonymous>"))); };
  const context = vm.createContext({ console: { log } });
  const RealmError = vm.runInContext("Error", context);
  let result;
  let script;
  try { script = new vm.Script(source); }
  catch (e) { result = "error\tSyntax\t" + e.message; }
  if (script) {
    try { result = "ok\t" + show(script.runInContext(context)); }
    catch (e) {
      result = "error\tUncaught\t" + (e instanceof RealmError ? Error.prototype.toString.call(e) : String(e));
    }
  }
  lines.push(JSON.stringify(source) + "\t" + JSON.stringify(normalise([...logged, result].join("\n"))));
}
process.stdout.write(lines.join("\n") + "\n");
