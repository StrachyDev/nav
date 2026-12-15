// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `RegExp`, `RegExp.prototype`, and the string methods that take a regular
//! expression: `match`, `matchAll`, `replace`, `replaceAll`, `search` and
//! `split`.
//!
//! A `RegExp` object is an internal object whose elements hold its `source`
//! and its flags, as strings; its compiled form comes from
//! [`regexp::cached`]. `lastIndex` is an ordinary own property, writable,
//! neither enumerable nor configurable.
//!
//! The engine has no symbols, so the protocol of the standard
//! (`Symbol.match`, `Symbol.replace`…) is followed directly: a string method
//! given an object that inherits from `RegExp.prototype` runs the method of
//! `RegExp.prototype` with it, and that method reads `flags`, `exec` and
//! `lastIndex` with ordinary property reads, as the standard does, so that a
//! script that overrides them sees the same calls. A regular expression
//! that overrides none of them takes a shorter path with the same results.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use super::string::from_units;
use super::{Args, Builtin, Global, Invoke, Member, to_integer, type_error};
use crate::heap::{self, Definition, Found, Internal, ObjectRef, PropertyKey};
use crate::regexp::{self, Flags, NONE, Regex, Source};
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

/// The flag properties, in the order the `flags` getter reads them.
const FLAG_NAMES: [(&str, char); 8] = [
    ("hasIndices", 'd'),
    ("global", 'g'),
    ("ignoreCase", 'i'),
    ("multiline", 'm'),
    ("dotAll", 's'),
    ("unicode", 'u'),
    ("unicodeSets", 'v'),
    ("sticky", 'y'),
];

/// The members of `RegExp.prototype`.
pub(super) fn prototype_member(name: &str) -> Option<Member> {
    Some(match name {
        "exec" => Member::Function(Builtin::RegExpExec),
        "test" => Member::Function(Builtin::RegExpTest),
        "toString" => Member::Function(Builtin::RegExpToString),
        "compile" => Member::Function(Builtin::RegExpCompile),
        "source" => Member::Getter(Builtin::RegExpSourceGetter),
        "flags" => Member::Getter(Builtin::RegExpFlagsGetter),
        "hasIndices" => Member::Getter(Builtin::RegExpHasIndicesGetter),
        "global" => Member::Getter(Builtin::RegExpGlobalGetter),
        "ignoreCase" => Member::Getter(Builtin::RegExpIgnoreCaseGetter),
        "multiline" => Member::Getter(Builtin::RegExpMultilineGetter),
        "dotAll" => Member::Getter(Builtin::RegExpDotAllGetter),
        "unicode" => Member::Getter(Builtin::RegExpUnicodeGetter),
        "unicodeSets" => Member::Getter(Builtin::RegExpUnicodeSetsGetter),
        "sticky" => Member::Getter(Builtin::RegExpStickyGetter),
        _ => return None,
    })
}

/// The static members of `RegExp`.
pub(super) fn static_member(name: &str) -> Option<Member> {
    match name {
        "escape" => Some(Member::Function(Builtin::RegExpEscape)),
        _ => None,
    }
}

/// The static members of `RegExp` that Node.js has and the engine does
/// not: the legacy `RegExp.$1`…, which the last match would set.
pub(super) const UNPROVIDED_STATICS: &[&str] = &[
    "$&",
    "$'",
    "$+",
    "$1",
    "$2",
    "$3",
    "$4",
    "$5",
    "$6",
    "$7",
    "$8",
    "$9",
    "$_",
    "$`",
    "input",
    "lastMatch",
    "lastParen",
    "leftContext",
    "rightContext",
];

/// `RegExp.escape` of a string with a lone surrogate: each lone surrogate
/// as `\udxxx`, the rest as [`escape`] writes it.
fn escape_units(units: &[u16]) -> String {
    let mut out = String::with_capacity(units.len());
    for piece in char::decode_utf16(units.iter().copied()) {
        match piece {
            Ok(c) => escape_char(&mut out, c),
            Err(lone) => out.push_str(&format!("\\u{:04x}", lone.unpaired_surrogate())),
        }
    }
    out
}

/// `RegExp.escape`: `text` as a pattern that matches it.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        escape_char(&mut out, c);
    }
    out
}

/// Appends the escape of `c` to `out`, whose emptiness tells the first.
fn escape_char(out: &mut String, c: char) {
    let code = u32::from(c);
    if out.is_empty() && c.is_ascii_alphanumeric() {
        out.push_str(&format!("\\x{code:02x}"));
        return;
    }
    match c {
        '^' | '$' | '\\' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
        | '/' => {
            out.push('\\');
            out.push(c);
        }
        '\t' => out.push_str("\\t"),
        '\n' => out.push_str("\\n"),
        '\u{b}' => out.push_str("\\v"),
        '\u{c}' => out.push_str("\\f"),
        '\r' => out.push_str("\\r"),
        ','
        | '-'
        | '='
        | '<'
        | '>'
        | '#'
        | '&'
        | '!'
        | '%'
        | ':'
        | ';'
        | '@'
        | '~'
        | '\''
        | '`'
        | '"'
        | ' '
        | '\u{a0}'
        | '\u{1680}'
        | '\u{2000}'..='\u{200a}'
        | '\u{2028}'
        | '\u{2029}'
        | '\u{202f}'
        | '\u{205f}'
        | '\u{3000}'
        | '\u{feff}' => {
            if code <= 0xff {
                out.push_str(&format!("\\x{code:02x}"));
            } else {
                out.push_str(&format!("\\u{code:04x}"));
            }
        }
        c => out.push(c),
    }
}

/// The key of a named property.
fn key(name: &str) -> PropertyKey {
    PropertyKey::Name(Arc::from(name))
}

/// A refusal with `message`.
fn unsupported(message: &str) -> Error {
    Error::new(ErrorKind::Unsupported, message)
}

/// The source and flags of a `RegExp` object: its source is a string in
/// either form, one with a lone surrogate when its pattern has one.
fn state(object: &ObjectRef) -> Option<(JsValue, Flags)> {
    if heap::internal_kind(object) != Some(Internal::RegExp) {
        return None;
    }
    match heap::internal_slots(object).as_slice() {
        [
            source @ (JsValue::String(_) | JsValue::IllFormed(_)),
            JsValue::String(flags),
        ] => Some((source.clone(), Flags::parse(flags)?)),
        _ => None,
    }
}

/// The object, source and flags of a `RegExp` value.
fn as_regexp(value: &JsValue) -> Option<(ObjectRef, JsValue, Flags)> {
    let object = value.as_object()?;
    let (source, flags) = state(object)?;
    Some((object.clone(), source, flags))
}

/// A string value as the text of a pattern.
fn pattern_of(source: &JsValue) -> Result<Source, Error> {
    match source {
        JsValue::String(text) => Ok(Source::Text(Arc::clone(text))),
        JsValue::IllFormed(units) => Ok(Source::Units(Arc::clone(units))),
        _ => Err(Error::new(ErrorKind::Internal, "a pattern is no string")),
    }
}

/// The code units of a string value, in either form.
fn string_units(string: &JsValue) -> Vec<u16> {
    string.units().unwrap_or_default().into_owned()
}

/// `ToString(value)` as code units, without running the script.
fn to_units(value: &JsValue) -> Result<Vec<u16>, Error> {
    Ok(string_units(&value::to_string_value(value)?))
}

/// `RegExp.prototype`.
fn prototype() -> Result<ObjectRef, Error> {
    match heap::global(Global::RegExpPrototype)? {
        JsValue::Object(object) => Ok(object),
        _ => Err(Error::new(
            ErrorKind::Internal,
            "RegExp.prototype is no object",
        )),
    }
}

/// Whether `value` is `RegExp.prototype`.
fn is_prototype(value: &JsValue) -> bool {
    value
        .as_object()
        .is_some_and(|object| heap::namespace_of(object) == Some(Global::RegExpPrototype))
}

/// Whether `value` is an object that inherits from `RegExp.prototype`, and
/// so has `Symbol.match`, `Symbol.replace`… in the standard.
fn has_protocol(value: &JsValue) -> Result<bool, Error> {
    if value.as_object().is_none() {
        return Ok(false);
    }
    let mut current = value.clone();
    for _ in 0..10_000 {
        if is_prototype(&current) {
            return Ok(true);
        }
        current = heap::prototype_of(&current)?;
        if current.as_object().is_none() {
            return Ok(false);
        }
    }
    Err(Error::new(
        ErrorKind::Limit,
        "a prototype chain is too long",
    ))
}

/// `IsRegExp`.
fn is_regexp(value: &JsValue) -> Result<bool, Error> {
    Ok(as_regexp(value).is_some() || has_protocol(value)?)
}

/// Whether `object` is a `RegExp` inheriting from `RegExp.prototype` with
/// none of `names` of its own: the properties the standard reads are then
/// the built-in ones, and the shorter path gives the same results.
fn plain(object: &ObjectRef, names: &[&str]) -> Result<bool, Error> {
    if state(object).is_none() {
        return Ok(false);
    }
    if !is_prototype(&heap::prototype_of(&JsValue::Object(object.clone()))?) {
        return Ok(false);
    }
    for name in names {
        if heap::has_own(object, &key(name))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The properties the `flags` getter depends on, itself included.
fn flag_property_names() -> [&'static str; 9] {
    [
        "flags",
        "hasIndices",
        "global",
        "ignoreCase",
        "multiline",
        "dotAll",
        "unicode",
        "unicodeSets",
        "sticky",
    ]
}

/// How V8 shows a value in the error of a method called on the wrong
/// receiver (`NoSideEffectsToString`).
fn describe(value: &JsValue) -> Result<String, Error> {
    super::receiver_text(value)
}

/// The `TypeError` of a method of `RegExp.prototype` called on `value`.
fn incompatible(method: &str, value: &JsValue) -> Result<Error, Error> {
    Ok(type_error(format!(
        "Method RegExp.prototype.{method} called on incompatible receiver {}",
        describe(value)?
    )))
}

/// `ToLength`, capped at the longest string.
fn to_length(value: &JsValue) -> Result<usize, Error> {
    let number = to_integer(value)?;
    Ok(if number <= 0.0 {
        0
    } else if number >= heap::MAX_STRING_LENGTH as f64 {
        heap::MAX_STRING_LENGTH
    } else {
        number as usize
    })
}

/// A string and its UTF-16 code units.
type Converted = (Arc<str>, Rc<[u16]>);

thread_local! {
    /// The UTF-16 code units of the last string searched, which a loop of
    /// `exec` over one string reuses instead of converting it each time.
    /// It holds a string, no value of the script; each run has its thread.
    static LAST_INPUT: RefCell<Option<Converted>> = const { RefCell::new(None) };
}

/// The UTF-16 code units of a string to search, in either form, converted
/// once for a series of searches.
fn input_units(text: &JsValue) -> Rc<[u16]> {
    let JsValue::String(text) = text else {
        return Rc::from(string_units(text));
    };
    LAST_INPUT.with(|last| {
        let mut last = last.borrow_mut();
        if let Some((cached, units)) = last.as_ref()
            && Arc::ptr_eq(cached, text)
        {
            return Rc::clone(units);
        }
        let converted: Rc<[u16]> = text.encode_utf16().collect();
        *last = Some((Arc::clone(text), Rc::clone(&converted)));
        converted
    })
}

/// A new `RegExp` object of `source`, a string already escaped, and
/// `flags`.
fn create(source: JsValue, flags: Flags) -> Result<JsValue, Error> {
    let object = heap::new_internal_object(Internal::RegExp, &prototype()?)?;
    heap::set_internal_slots(
        &object,
        vec![source, JsValue::String(Arc::from(flags.text()))],
    );
    heap::define_own(
        &object,
        &key("lastIndex"),
        Definition::Data {
            value: JsValue::Number(0.0),
            enumerable: false,
            writable: true,
            configurable: false,
        },
    )?;
    Ok(JsValue::Object(object))
}

/// The compiled form of `source` with `flags`: compiling costs a step per
/// unit of the pattern.
fn compiled(cx: &mut Args<'_>, source: &JsValue, flags: Flags) -> Result<Rc<Regex>, Error> {
    let source = pattern_of(source)?;
    let (regex, fresh) = regexp::cached(&source, flags)?;
    if fresh {
        cx.charge(source.len().saturating_mul(super::WORK_PER_STEP))?;
    }
    Ok(regex)
}

/// The `source` of a pattern in either form, escaped as V8 does.
fn escaped(pattern: &JsValue) -> Result<JsValue, Error> {
    match pattern_of(pattern)? {
        Source::Text(text) => Ok(JsValue::String(Arc::from(regexp::escape_source(&text)))),
        Source::Units(units) => Ok(value::from_units(&regexp::escape_source_units(&units))),
    }
}

/// A new `RegExp` object for a literal `/pattern/flags`, which the parser
/// checked with [`Regex::new`]: each evaluation of a literal makes one.
pub(super) fn literal(pattern: &str, flags: Flags) -> Result<JsValue, Error> {
    regexp::cached(&Source::Text(Arc::from(pattern)), flags)?;
    create(
        JsValue::String(Arc::from(regexp::escape_source(pattern))),
        flags,
    )
}

/// `RegExpInitialize` on a new object: the pattern and flags as strings,
/// compiled once to report its errors.
fn initialize(cx: &mut Args<'_>, pattern: &JsValue, flags: &JsValue) -> Result<JsValue, Error> {
    let pattern = match pattern {
        JsValue::Undefined => JsValue::string(""),
        other => value::to_string_value(other)?,
    };
    let flags_text = match flags {
        JsValue::Undefined => Arc::from(""),
        other => value::to_js_string(other)?,
    };
    let Some(flags) = Flags::parse(&flags_text) else {
        return Err(Error::new(
            ErrorKind::Uncaught,
            format!("SyntaxError: Invalid flags supplied to RegExp constructor '{flags_text}'"),
        ));
    };
    compiled(cx, &pattern, flags)?;
    create(escaped(&pattern)?, flags)
}

/// The `RegExp` function, called with `new` or without.
fn constructor(cx: &mut Args<'_>, with_new: bool) -> Result<JsValue, Error> {
    let pattern = cx.arg(0);
    let flags = cx.arg(1);
    let pattern_is_regexp = is_regexp(&pattern)?;
    if !with_new && pattern_is_regexp && matches!(flags, JsValue::Undefined) {
        let constructor = cx.get(&pattern, &key("constructor"))?;
        let regexp = heap::builtin_function(Builtin::RegExpConstructor)?;
        if value::strict_equals(&constructor, &regexp) {
            return Ok(pattern);
        }
    }
    let (pattern, flags) = if let Some((_, source, original)) = as_regexp(&pattern) {
        let flags = match flags {
            JsValue::Undefined => JsValue::String(Arc::from(original.text())),
            other => other,
        };
        (source, flags)
    } else if pattern_is_regexp {
        let source = cx.get(&pattern, &key("source"))?;
        let flags = match flags {
            JsValue::Undefined => cx.get(&pattern, &key("flags"))?,
            other => other,
        };
        (source, flags)
    } else {
        (pattern, flags)
    };
    initialize(cx, &pattern, &flags)
}

/// `new RegExp(...)`.
pub(super) fn construct(
    invoke: &mut dyn Invoke,
    args: Vec<JsValue>,
    text: &str,
) -> Result<JsValue, Error> {
    let mut cx = Args {
        invoke,
        this: JsValue::Undefined,
        args,
        text,
    };
    constructor(&mut cx, true)
}

/// `RegExpCreate(pattern, undefined)`, for `match` and `search` given a
/// string.
fn regexp_create(cx: &mut Args<'_>, pattern: &JsValue) -> Result<JsValue, Error> {
    initialize(cx, pattern, &JsValue::Undefined)
}

/// The `source` getter.
fn source_of(this: &JsValue) -> Result<JsValue, Error> {
    if let Some((_, source, _)) = as_regexp(this) {
        return Ok(source);
    }
    if is_prototype(this) {
        return Ok(JsValue::string("(?:)"));
    }
    Err(getter_error("source", this))
}

/// The `TypeError` of a getter of `RegExp.prototype` called on `this`.
fn getter_error(name: &str, this: &JsValue) -> Error {
    if this.as_object().is_some() {
        type_error(format!(
            "RegExp.prototype.{name} getter called on non-RegExp object"
        ))
    } else if matches!(this, JsValue::IllFormed(_)) {
        // The message would show the string.
        value::ill_formed_unsupported()
    } else {
        type_error(format!(
            "RegExp.prototype.{name} getter called on non-object {}",
            value::to_js_string(this).unwrap_or_else(|_| Arc::from(""))
        ))
    }
}

/// One of the flag getters.
fn flag_of(this: &JsValue, name: &str, letter: char) -> Result<JsValue, Error> {
    if let Some((_, _, flags)) = as_regexp(this) {
        return Ok(JsValue::Boolean(flags.text().contains(letter)));
    }
    if is_prototype(this) {
        return Ok(JsValue::Undefined);
    }
    Err(getter_error(name, this))
}

/// The `flags` getter, reading each flag property with `get`.
fn flags_of(
    this: &JsValue,
    get: &mut dyn FnMut(&JsValue, &str) -> Result<JsValue, Error>,
) -> Result<String, Error> {
    if this.as_object().is_none() {
        return Err(type_error(format!(
            "RegExp.prototype.flags getter called on non-object {}",
            value::to_js_string(this)?
        )));
    }
    let mut text = String::new();
    for (name, letter) in FLAG_NAMES {
        if value::to_boolean(&get(this, name)?) {
            text.push(letter);
        }
    }
    Ok(text)
}

/// Reads a property without running the script: the built-in getters of
/// `RegExp.prototype` run here, any other getter is refused. For the
/// conversions to strings, which must not run the script.
fn pure_get(this: &JsValue, name: &str) -> Result<JsValue, Error> {
    match heap::lookup(this, &key(name))? {
        Found::Value(value) => Ok(value),
        Found::Getter(JsValue::Undefined) => Ok(JsValue::Undefined),
        Found::Getter(JsValue::Function(getter)) => match heap::callable(&getter)? {
            heap::Callable::Builtin(builtin) => run_getter(builtin, this, &mut pure_get),
            _ => Err(unsupported(
                "converting a regular expression whose flags or source a script getter gives is not supported yet",
            )),
        },
        Found::Getter(_) => Err(Error::new(ErrorKind::Internal, "a getter is no function")),
    }
}

/// Runs a built-in getter of `RegExp.prototype`.
fn run_getter(
    builtin: Builtin,
    this: &JsValue,
    get: &mut dyn FnMut(&JsValue, &str) -> Result<JsValue, Error>,
) -> Result<JsValue, Error> {
    let flag = |name: &str| {
        let letter = FLAG_NAMES
            .iter()
            .find(|(other, _)| *other == name)
            .map_or('?', |(_, letter)| *letter);
        flag_of(this, name, letter)
    };
    match builtin {
        Builtin::RegExpSourceGetter => source_of(this),
        Builtin::RegExpFlagsGetter => Ok(JsValue::String(Arc::from(flags_of(this, get)?))),
        Builtin::RegExpHasIndicesGetter => flag("hasIndices"),
        Builtin::RegExpGlobalGetter => flag("global"),
        Builtin::RegExpIgnoreCaseGetter => flag("ignoreCase"),
        Builtin::RegExpMultilineGetter => flag("multiline"),
        Builtin::RegExpDotAllGetter => flag("dotAll"),
        Builtin::RegExpUnicodeGetter => flag("unicode"),
        Builtin::RegExpUnicodeSetsGetter => flag("unicodeSets"),
        Builtin::RegExpStickyGetter => flag("sticky"),
        _ => Err(unsupported(
            "converting a regular expression whose flags or source a script getter gives is not supported yet",
        )),
    }
}

/// `RegExp.prototype.toString` without running the script, for the
/// conversions of a value inheriting from `RegExp.prototype` to a string.
pub(crate) fn to_display(value: &JsValue) -> Result<Arc<str>, Error> {
    if let Some(object) = value.as_object()
        && plain(object, &["source", "flags"])?
        && let Some((source, flags)) = state(object)
        && flag_property_names()
            .iter()
            .all(|name| heap::has_own(object, &key(name)).is_ok_and(|own| !own))
    {
        // A source with a lone surrogate is refused: the text is UTF-8.
        let source = value::to_js_string(&source)?;
        return Ok(Arc::from(format!("/{source}/{}", flags.text())));
    }
    let source = value::to_js_string(&pure_get(value, "source")?)?;
    let flags = value::to_js_string(&pure_get(value, "flags")?)?;
    Ok(Arc::from(format!("/{source}/{flags}")))
}

/// What `console.log` shows of a regular expression, before its own
/// properties: `/a/g`, after its constructor when that is not `RegExp`.
pub(crate) fn inspect_base(object: &ObjectRef) -> Result<String, Error> {
    let value = JsValue::Object(object.clone());
    match heap::constructor_name(object)? {
        None => {
            // Node.js shows a copy, which has a prototype.
            let (source, flags) =
                state(object).unwrap_or((JsValue::string("(?:)"), Flags::default()));
            Ok(format!(
                "[RegExp: null prototype] /{}/{}",
                value::to_js_string(&source)?,
                flags.text()
            ))
        }
        Some(name) if &*name == "RegExp" => Ok(to_display(&value)?.to_string()),
        Some(name) => Ok(format!("{name} {}", to_display(&value)?)),
    }
}

/// The flags of `rx` as the methods of `RegExp.prototype` read them:
/// `ToString(Get(rx, "flags"))`.
fn read_flags(cx: &mut Args<'_>, rx: &JsValue) -> Result<String, Error> {
    if let Some(object) = rx.as_object()
        && plain(object, &flag_property_names())?
        && let Some((_, flags)) = state(object)
    {
        return Ok(flags.text());
    }
    let flags = cx.get(rx, &key("flags"))?;
    Ok(value::to_js_string(&flags)?.to_string())
}

/// `Get(rx, "lastIndex")`.
fn get_last_index(cx: &mut Args<'_>, rx: &JsValue) -> Result<JsValue, Error> {
    cx.get(rx, &key("lastIndex"))
}

/// `Set(rx, "lastIndex", value, true)`.
fn set_last_index(cx: &mut Args<'_>, rx: &JsValue, value: JsValue) -> Result<(), Error> {
    cx.set(rx, &key("lastIndex"), value)
}

/// A match of `RegExpExec`: from the built-in `exec`, as slots, or the
/// object a script's `exec` returned.
enum Exec {
    Slots(Rc<Regex>, Vec<u32>),
    Object(JsValue),
}

/// A match of the built-in `exec`: the compiled pattern and the slots of
/// its groups.
type Matched = (Rc<Regex>, Vec<u32>);

/// `RegExpBuiltinExec`.
fn builtin_exec(cx: &mut Args<'_>, rx: &JsValue, input: &[u16]) -> Result<Option<Matched>, Error> {
    let Some((_, source, flags)) = as_regexp(rx) else {
        return Err(incompatible("exec", rx)?);
    };
    let regex = compiled(cx, &source, flags)?;
    let mut last_index = to_length(&get_last_index(cx, rx)?)?;
    let keeps = flags.global || flags.sticky;
    if !keeps {
        last_index = 0;
    }
    let length = input.len();
    if last_index > length {
        if keeps {
            set_last_index(cx, rx, JsValue::Number(0.0))?;
        }
        return Ok(None);
    }
    // V8 starts a `u` match inside a surrogate pair at the pair first, and
    // when none starts there, sticky, inside the pair: a search from the
    // pair covers the positions after it.
    let inside = flags.unicode && regexp::inside_pair(input, last_index);
    let found = {
        let mut meter = |work: usize| cx.charge(work);
        let start = if inside { last_index - 1 } else { last_index };
        match regex.exec(input, start, flags.sticky, &mut meter)? {
            None if inside && flags.sticky => regex.exec(input, last_index, true, &mut meter)?,
            found => found,
        }
    };
    match found {
        None => {
            if keeps {
                set_last_index(cx, rx, JsValue::Number(0.0))?;
            }
            Ok(None)
        }
        Some(slots) => {
            if keeps {
                set_last_index(cx, rx, JsValue::Number(f64::from(slots[1])))?;
            }
            Ok(Some((regex, slots)))
        }
    }
}

/// `RegExpExec(rx, s)`: a script's `exec` if it has one, else the
/// built-in one.
fn regexp_exec(
    cx: &mut Args<'_>,
    rx: &JsValue,
    text: &JsValue,
    input: &[u16],
) -> Result<Option<Exec>, Error> {
    if let Some(object) = rx.as_object()
        && plain(object, &["exec"])?
    {
        return Ok(builtin_exec(cx, rx, input)?.map(|(regex, slots)| Exec::Slots(regex, slots)));
    }
    let exec = cx.get(rx, &key("exec"))?;
    if let JsValue::Function(function) = &exec {
        let builtin = matches!(
            heap::callable(function)?,
            heap::Callable::Builtin(Builtin::RegExpExec)
        );
        if !builtin {
            let result = cx.call(&exec, rx.clone(), vec![text.clone()])?;
            return match result {
                JsValue::Null => Ok(None),
                JsValue::Object(_) | JsValue::Function(_) => Ok(Some(Exec::Object(result))),
                _ => Err(type_error(
                    "RegExp exec method returned something other than an Object or null",
                )),
            };
        }
    }
    Ok(builtin_exec(cx, rx, input)?.map(|(regex, slots)| Exec::Slots(regex, slots)))
}

/// The units between two slots.
fn slice<'a>(input: &'a [u16], slots: &[u32], group: usize) -> Option<&'a [u16]> {
    let start = slots[group * 2];
    if start == NONE {
        return None;
    }
    Some(&input[start as usize..slots[group * 2 + 1] as usize])
}

/// For each group in order, its name when the standard sets it on `groups`
/// (the first group of each name that took part, or every one until one
/// does), with its index.
fn named_groups(regex: &Regex, slots: &[u32]) -> Vec<(Arc<str>, usize)> {
    let mut matched: Vec<Arc<str>> = Vec::new();
    let mut out = Vec::new();
    for (group, name) in regex.group_names.iter().enumerate() {
        let Some(name) = name else { continue };
        if matched.contains(name) {
            continue;
        }
        if slots[group * 2] != NONE {
            matched.push(Arc::clone(name));
        }
        out.push((Arc::clone(name), group));
    }
    out
}

/// A new object without prototype with these properties, in order; a
/// repeated name keeps its first place and takes the last value.
fn null_object(entries: Vec<(Arc<str>, JsValue)>) -> Result<JsValue, Error> {
    let object = heap::new_object(entries)?;
    heap::set_prototype(&object, &JsValue::Null)?;
    Ok(JsValue::Object(object))
}

/// The `groups` object of a match.
fn groups_object(regex: &Regex, slots: &[u32], input: &[u16]) -> Result<JsValue, Error> {
    if !regex.has_names() {
        return Ok(JsValue::Undefined);
    }
    let mut entries = Vec::new();
    for (name, group) in named_groups(regex, slots) {
        let value = match slice(input, slots, group) {
            Some(units) => from_units(units)?,
            None => JsValue::Undefined,
        };
        entries.push((name, value));
    }
    null_object(entries)
}

/// The array `exec` returns.
fn match_array(
    regex: &Regex,
    text: &JsValue,
    input: &[u16],
    slots: &[u32],
) -> Result<JsValue, Error> {
    let groups = regex.capture_count + 1;
    let mut elements = Vec::with_capacity(groups);
    for group in 0..groups {
        elements.push(match slice(input, slots, group) {
            Some(units) => from_units(units)?,
            None => JsValue::Undefined,
        });
    }
    let array = heap::new_array(elements)?;
    let define =
        |name: &str, value: JsValue| heap::define_own(&array, &key(name), Definition::data(value));
    define("index", JsValue::Number(f64::from(slots[0])))?;
    define("input", text.clone())?;
    define("groups", groups_object(regex, slots, input)?)?;
    if regex.flags.has_indices {
        let mut pairs = Vec::with_capacity(groups);
        for group in 0..groups {
            pairs.push(if slots[group * 2] == NONE {
                JsValue::Undefined
            } else {
                JsValue::Object(heap::new_array(vec![
                    JsValue::Number(f64::from(slots[group * 2])),
                    JsValue::Number(f64::from(slots[group * 2 + 1])),
                ])?)
            });
        }
        let index_groups = if regex.has_names() {
            let entries = named_groups(regex, slots)
                .into_iter()
                .map(|(name, group)| (name, pairs[group].clone()))
                .collect();
            null_object(entries)?
        } else {
            JsValue::Undefined
        };
        let indices = heap::new_array(pairs)?;
        heap::define_own(&indices, &key("groups"), Definition::data(index_groups))?;
        define("indices", JsValue::Object(indices))?;
    }
    Ok(JsValue::Object(array))
}

/// What the replacement of a match needs from it.
struct Record {
    matched: Vec<u16>,
    position: usize,
    captures: Vec<Option<Vec<u16>>>,
    groups: Groups,
}

/// The `groups` of a match, for `$<name>` and replacement functions.
enum Groups {
    None,
    /// Of the built-in `exec`, not made into an object unless needed.
    Slots(Rc<Regex>, Vec<u32>),
    Object(JsValue),
}

impl Exec {
    /// Reads a match as `RegExp.prototype[Symbol.replace]` does.
    fn record(self, cx: &mut Args<'_>, input: &[u16]) -> Result<Record, Error> {
        match self {
            Exec::Slots(regex, slots) => {
                let matched = slice(input, &slots, 0).unwrap_or(&[]).to_vec();
                let captures = (1..=regex.capture_count)
                    .map(|group| slice(input, &slots, group).map(<[u16]>::to_vec))
                    .collect();
                let groups = if regex.has_names() {
                    Groups::Slots(Rc::clone(&regex), slots.clone())
                } else {
                    Groups::None
                };
                Ok(Record {
                    matched,
                    position: slots[0] as usize,
                    captures,
                    groups,
                })
            }
            Exec::Object(result) => {
                let length = cx.length_of(&result)?;
                let count = length.saturating_sub(1);
                let matched = to_units(&cx.get(&result, &super::index_key(0))?)?;
                let position = to_integer(&cx.get(&result, &key("index"))?)?;
                let position = position.max(0.0).min(input.len() as f64) as usize;
                let mut captures = Vec::with_capacity(count);
                for index in 1..=count {
                    let capture = cx.get(&result, &super::index_key(index))?;
                    captures.push(match capture {
                        JsValue::Undefined => None,
                        other => Some(to_units(&other)?),
                    });
                }
                let groups = match cx.get(&result, &key("groups"))? {
                    JsValue::Undefined => Groups::None,
                    other => Groups::Object(other),
                };
                Ok(Record {
                    matched,
                    position,
                    captures,
                    groups,
                })
            }
        }
    }

    /// `ToString(Get(result, "0"))`.
    fn matched(&self, cx: &mut Args<'_>, input: &[u16]) -> Result<Vec<u16>, Error> {
        match self {
            Exec::Slots(_, slots) => Ok(slice(input, slots, 0).unwrap_or(&[]).to_vec()),
            Exec::Object(result) => to_units(&cx.get(result, &super::index_key(0))?),
        }
    }
}

/// `GetSubstitution`.
fn substitute(
    cx: &mut Args<'_>,
    out: &mut Vec<u16>,
    template: &[u16],
    record: &Record,
    text: &[u16],
    input: &[u16],
) -> Result<(), Error> {
    let dollar = u16::from(b'$');
    let digit = |unit: u16| (u16::from(b'0')..=u16::from(b'9')).contains(&unit);
    let mut index = 0;
    while index < template.len() {
        let unit = template[index];
        let next = template.get(index + 1).copied();
        if unit != dollar || next.is_none() {
            out.push(unit);
            index += 1;
            continue;
        }
        let next = next.unwrap_or(0);
        if next == dollar {
            out.push(dollar);
            index += 2;
        } else if next == u16::from(b'&') {
            out.extend_from_slice(&record.matched);
            index += 2;
        } else if next == u16::from(b'`') {
            out.extend_from_slice(&text[..record.position.min(text.len())]);
            index += 2;
        } else if next == u16::from(b'\'') {
            let tail = (record.position + record.matched.len()).min(text.len());
            out.extend_from_slice(&text[tail..]);
            index += 2;
        } else if digit(next) {
            let count = record.captures.len();
            let first = usize::from(next - u16::from(b'0'));
            let two = template.get(index + 2).copied().filter(|&unit| digit(unit));
            let (group, length) = match two {
                Some(second) => {
                    let both = first * 10 + usize::from(second - u16::from(b'0'));
                    if both > count { (first, 2) } else { (both, 3) }
                }
                None => (first, 2),
            };
            if (1..=count).contains(&group) {
                if let Some(capture) = &record.captures[group - 1] {
                    out.extend_from_slice(capture);
                }
            } else {
                out.extend_from_slice(&template[index..index + length]);
            }
            index += length;
        } else if next == u16::from(b'<') {
            let close = template[index..]
                .iter()
                .position(|&unit| unit == u16::from(b'>'));
            match (close, &record.groups) {
                (None, _) | (_, Groups::None) => {
                    out.extend_from_slice(&template[index..index + 2]);
                    index += 2;
                }
                (Some(close), groups) => {
                    // A name with a lone surrogate is the name of no group.
                    let name = String::from_utf16(&template[index + 2..index + close]).ok();
                    match groups {
                        Groups::Slots(regex, slots) => {
                            let found = named_groups(regex, slots)
                                .into_iter()
                                .rev()
                                .find(|(other, _)| Some(&**other) == name.as_deref());
                            if let Some((_, group)) = found
                                && let Some(capture) = slice(input, slots, group)
                            {
                                out.extend_from_slice(capture);
                            }
                        }
                        Groups::Object(object) => {
                            if matches!(object, JsValue::Null) {
                                return Err(type_error(
                                    "Cannot convert undefined or null to object",
                                ));
                            }
                            let Some(name) = name else {
                                return Err(unsupported(
                                    "a property key with a lone surrogate is not supported yet",
                                ));
                            };
                            let capture =
                                cx.get(object, &PropertyKey::from_name(Arc::from(name)))?;
                            if !matches!(capture, JsValue::Undefined) {
                                out.extend_from_slice(&to_units(&capture)?);
                            }
                        }
                        Groups::None => {}
                    }
                    index += close + 1;
                }
            }
        } else {
            out.push(unit);
            index += 1;
        }
    }
    Ok(())
}

/// Refuses a result longer than the longest string.
fn check_length(units: usize) -> Result<(), Error> {
    if units > heap::MAX_STRING_LENGTH {
        Err(heap::string_too_long())
    } else {
        Ok(())
    }
}

/// `RegExp.prototype[Symbol.replace]`.
fn symbol_replace(
    cx: &mut Args<'_>,
    rx: &JsValue,
    string: &JsValue,
    replace_value: &JsValue,
) -> Result<JsValue, Error> {
    let text = value::to_string_value(string)?;
    let input = input_units(&text);
    let functional = matches!(replace_value, JsValue::Function(_));
    let template = if functional {
        Vec::new()
    } else {
        to_units(replace_value)?
    };
    let flags = read_flags(cx, rx)?;
    let global = flags.contains('g');
    let full_unicode = flags.contains('u') || flags.contains('v');
    if global {
        set_last_index(cx, rx, JsValue::Number(0.0))?;
    }
    let mut results = Vec::new();
    loop {
        let Some(result) = regexp_exec(cx, rx, &text, &input)? else {
            break;
        };
        if !global {
            results.push(result);
            break;
        }
        let matched = result.matched(cx, &input)?;
        results.push(result);
        if matched.is_empty() {
            let this_index = to_length(&get_last_index(cx, rx)?)?;
            let next = regexp::advance_index(&input, this_index, full_unicode);
            set_last_index(cx, rx, JsValue::Number(next as f64))?;
        }
    }
    let mut out: Vec<u16> = Vec::new();
    let mut next_source = 0;
    for result in results {
        let record = result.record(cx, &input)?;
        let mut replacement = Vec::new();
        if functional {
            let mut args = Vec::with_capacity(record.captures.len() + 4);
            args.push(from_units(&record.matched)?);
            for capture in &record.captures {
                args.push(match capture {
                    Some(units) => from_units(units)?,
                    None => JsValue::Undefined,
                });
            }
            args.push(JsValue::Number(record.position as f64));
            args.push(text.clone());
            match &record.groups {
                Groups::None => {}
                Groups::Slots(regex, slots) => args.push(groups_object(regex, slots, &input)?),
                Groups::Object(object) => args.push(object.clone()),
            }
            let value = cx.call(replace_value, JsValue::Undefined, args)?;
            replacement.extend_from_slice(&to_units(&value)?);
        } else {
            substitute(cx, &mut replacement, &template, &record, &input, &input)?;
        }
        if record.position >= next_source {
            out.extend_from_slice(&input[next_source..record.position]);
            out.extend_from_slice(&replacement);
            check_length(out.len())?;
            next_source = record.position + record.matched.len();
        }
    }
    if next_source < input.len() {
        out.extend_from_slice(&input[next_source..]);
    }
    check_length(out.len())?;
    from_units(&out)
}

/// `RegExp.prototype[Symbol.match]`.
fn symbol_match(cx: &mut Args<'_>, rx: &JsValue, string: &JsValue) -> Result<JsValue, Error> {
    let text = value::to_string_value(string)?;
    let input = input_units(&text);
    let flags = read_flags(cx, rx)?;
    if !flags.contains('g') {
        return match regexp_exec(cx, rx, &text, &input)? {
            None => Ok(JsValue::Null),
            Some(Exec::Slots(regex, slots)) => match_array(&regex, &text, &input, &slots),
            Some(Exec::Object(result)) => Ok(result),
        };
    }
    let full_unicode = flags.contains('u') || flags.contains('v');
    set_last_index(cx, rx, JsValue::Number(0.0))?;
    let mut found = Vec::new();
    loop {
        let Some(result) = regexp_exec(cx, rx, &text, &input)? else {
            return if found.is_empty() {
                Ok(JsValue::Null)
            } else {
                Ok(JsValue::Object(heap::new_array(found)?))
            };
        };
        let matched = result.matched(cx, &input)?;
        if found.len() >= heap::MAX_ARRAY_LENGTH {
            return Err(Error::new(ErrorKind::Limit, "an array grew too long"));
        }
        found.push(from_units(&matched)?);
        if matched.is_empty() {
            let this_index = to_length(&get_last_index(cx, rx)?)?;
            let next = regexp::advance_index(&input, this_index, full_unicode);
            set_last_index(cx, rx, JsValue::Number(next as f64))?;
        }
    }
}

/// Checks that `SpeciesConstructor(rx, %RegExp%)` is `%RegExp%`: no
/// `constructor`, `RegExp` itself, or an object with no `Symbol.species` on
/// its chain. A constructor that has one (`Array`, `Map`, a class extending
/// `RegExp`…) would make the matcher: refused. A `constructor` that is not
/// an object throws V8's error.
fn check_species(constructor: &JsValue) -> Result<(), Error> {
    match constructor {
        JsValue::Undefined => return Ok(()),
        JsValue::Object(_) | JsValue::Function(_) => {}
        _ => return Err(type_error("The .constructor property is not an object")),
    }
    let mut current = constructor.clone();
    let mut first = true;
    for _ in 0..10_000 {
        if current.as_object().is_none() {
            return Ok(());
        }
        if let JsValue::Function(function) = &current
            && let heap::Callable::Builtin(builtin) = heap::callable(function)?
        {
            match builtin {
                Builtin::RegExpConstructor if first => return Ok(()),
                Builtin::RegExpConstructor
                | Builtin::ArrayConstructor
                | Builtin::MapConstructor
                | Builtin::SetConstructor
                | Builtin::PromiseConstructor => {
                    return Err(unsupported(
                        "`matchAll` with a constructor that has a `Symbol.species` is not supported yet",
                    ));
                }
                _ => {}
            }
        }
        current = heap::prototype_of(&current)?;
        first = false;
    }
    Err(Error::new(
        ErrorKind::Limit,
        "a prototype chain is too long",
    ))
}

/// `RegExp.prototype[Symbol.matchAll]`: a RegExp String Iterator over a
/// copy of `rx`, made with its flags and starting at its `lastIndex`.
fn symbol_match_all(cx: &mut Args<'_>, rx: &JsValue, string: &JsValue) -> Result<JsValue, Error> {
    let text = value::to_string_value(string)?;
    let species = cx.get(rx, &key("constructor"))?;
    check_species(&species)?;
    let flags = value::to_js_string(&cx.get(rx, &key("flags"))?)?;
    let matcher = {
        let mut copy = Args {
            invoke: &mut *cx.invoke,
            this: JsValue::Undefined,
            args: vec![rx.clone(), JsValue::String(Arc::clone(&flags))],
            text: "RegExp",
        };
        constructor(&mut copy, true)?
    };
    let last_index = to_length(&get_last_index(cx, rx)?)?;
    set_last_index(cx, &matcher, JsValue::Number(last_index as f64))?;
    let global = flags.contains('g');
    let unicode = flags.contains('u') || flags.contains('v');
    Ok(JsValue::Object(super::iterator::regexp_string_iterator(
        matcher, text, global, unicode,
    )?))
}

/// One step of a RegExp String Iterator: the next match of `matcher` in
/// `text`, its `lastIndex` moved past an empty match. `None` at the end.
pub(super) fn match_all_step(
    invoke: &mut dyn Invoke,
    matcher: &JsValue,
    text: &JsValue,
    unicode: bool,
) -> Result<Option<JsValue>, Error> {
    let mut cx = Args {
        invoke,
        this: JsValue::Undefined,
        args: Vec::new(),
        text: "",
    };
    let input = input_units(text);
    let result = match regexp_exec(&mut cx, matcher, text, &input)? {
        None => return Ok(None),
        Some(result) => result,
    };
    let matched = result.matched(&mut cx, &input)?;
    let found = match result {
        Exec::Slots(regex, slots) => match_array(&regex, text, &input, &slots)?,
        Exec::Object(object) => object,
    };
    if matched.is_empty() {
        let this_index = to_length(&get_last_index(&mut cx, matcher)?)?;
        let next = regexp::advance_index(&input, this_index, unicode);
        set_last_index(&mut cx, matcher, JsValue::Number(next as f64))?;
    }
    Ok(Some(found))
}

/// `String.prototype.matchAll`: a regular expression must be global; any
/// other value is made one, with `g`.
fn string_match_all(cx: &mut Args<'_>) -> Result<JsValue, Error> {
    coercible(cx, "matchAll")?;
    let this = cx.this.clone();
    let regexp = cx.arg(0);
    if !matches!(regexp, JsValue::Undefined | JsValue::Null) {
        if is_regexp(&regexp)? {
            let flags = cx.get(&regexp, &key("flags"))?;
            if matches!(flags, JsValue::Undefined | JsValue::Null) {
                return Err(type_error(
                    "The .flags property of the argument to String.prototype.matchAll cannot be null or undefined",
                ));
            }
            if !value::to_js_string(&flags)?.contains('g') {
                return Err(type_error(
                    "String.prototype.matchAll called with a non-global RegExp argument",
                ));
            }
        }
        if has_protocol(&regexp)? {
            return symbol_match_all(cx, &regexp, &this);
        }
    }
    let text = value::to_string_value(&this)?;
    let rx = initialize(cx, &regexp, &JsValue::string("g"))?;
    symbol_match_all(cx, &rx, &text)
}

/// `SameValue`: `NaN` is itself, `-0` is not `0`.
fn same_value(a: &JsValue, b: &JsValue) -> bool {
    match (a, b) {
        (JsValue::Number(a), JsValue::Number(b)) => {
            (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
        }
        _ => value::strict_equals(a, b),
    }
}

/// `RegExp.prototype[Symbol.search]`.
fn symbol_search(cx: &mut Args<'_>, rx: &JsValue, string: &JsValue) -> Result<JsValue, Error> {
    let text = value::to_string_value(string)?;
    let input = input_units(&text);
    let previous = get_last_index(cx, rx)?;
    if !same_value(&previous, &JsValue::Number(0.0)) {
        set_last_index(cx, rx, JsValue::Number(0.0))?;
    }
    let result = regexp_exec(cx, rx, &text, &input)?;
    let current = get_last_index(cx, rx)?;
    if !same_value(&current, &previous) {
        set_last_index(cx, rx, previous)?;
    }
    match result {
        None => Ok(JsValue::Number(-1.0)),
        Some(Exec::Slots(_, slots)) => Ok(JsValue::Number(f64::from(slots[0]))),
        Some(Exec::Object(result)) => cx.get(&result, &key("index")),
    }
}

/// `RegExp.prototype[Symbol.split]`.
fn symbol_split(
    cx: &mut Args<'_>,
    rx: &JsValue,
    string: &JsValue,
    limit: &JsValue,
) -> Result<JsValue, Error> {
    let text = value::to_string_value(string)?;
    let input = input_units(&text);
    // `SpeciesConstructor(rx, %RegExp%)`: without symbols, only `Array`
    // among the constructors the engine has defines a species of its own.
    let constructor = cx.get(rx, &key("constructor"))?;
    let array_species = match &constructor {
        JsValue::Undefined => false,
        JsValue::Function(function) => matches!(
            heap::callable(function)?,
            heap::Callable::Builtin(Builtin::ArrayConstructor)
        ),
        JsValue::Object(_) => false,
        _ => return Err(type_error("The .constructor property is not an object")),
    };
    let flags = read_flags(cx, rx)?;
    let unicode_matching = flags.contains('u') || flags.contains('v');
    let new_flags = if flags.contains('y') {
        flags.clone()
    } else {
        format!("{flags}y")
    };
    let to_limit = |limit: &JsValue| -> Result<u32, Error> {
        Ok(match limit {
            JsValue::Undefined => u32::MAX,
            other => value::to_uint32(value::to_number(other)?),
        })
    };
    if array_species {
        // The splitter is an array, whose `exec` is missing.
        if to_limit(limit)? == 0 {
            return Ok(JsValue::Object(heap::new_array(Vec::new())?));
        }
        return Err(type_error(
            "Method RegExp.prototype.exec called on incompatible receiver [object Array]",
        ));
    }
    // `new RegExp(rx, newFlags)`: the splitter is never seen by the script.
    let source = match as_regexp(rx) {
        Some((_, source, _)) => source,
        None => value::to_string_value(&cx.get(rx, &key("source"))?)?,
    };
    let Some(splitter_flags) = Flags::parse(&new_flags) else {
        return Err(Error::new(
            ErrorKind::Uncaught,
            format!("SyntaxError: Invalid flags supplied to RegExp constructor '{new_flags}'"),
        ));
    };
    let splitter = compiled(cx, &source, splitter_flags)?;
    let limit = to_limit(limit)?;
    let mut parts: Vec<JsValue> = Vec::new();
    if limit == 0 {
        return Ok(JsValue::Object(heap::new_array(parts)?));
    }
    let size = input.len();
    let find = |cx: &mut Args<'_>, from: usize, sticky: bool| {
        let mut meter = |work: usize| cx.charge(work);
        splitter.exec(&input, from, sticky, &mut meter)
    };
    if size == 0 {
        if find(cx, 0, true)?.is_none() {
            parts.push(text);
        }
        return Ok(JsValue::Object(heap::new_array(parts)?));
    }
    let mut p = 0;
    let mut q = p;
    while q < size {
        // The first position from `q` where the sticky splitter matches.
        let Some(slots) = find(cx, q, false)? else {
            break;
        };
        let start = slots[0] as usize;
        if start >= size {
            break;
        }
        let end = (slots[1] as usize).min(size);
        if end == p {
            q = regexp::advance_index(&input, start, unicode_matching);
            continue;
        }
        parts.push(from_units(&input[p..start])?);
        if parts.len() as u64 == u64::from(limit) {
            return Ok(JsValue::Object(heap::new_array(parts)?));
        }
        p = end;
        for group in 1..=splitter.capture_count {
            parts.push(match slice(&input, &slots, group) {
                Some(units) => from_units(units)?,
                None => JsValue::Undefined,
            });
            if parts.len() as u64 == u64::from(limit) {
                return Ok(JsValue::Object(heap::new_array(parts)?));
            }
        }
        if parts.len() > heap::MAX_ARRAY_LENGTH {
            return Err(Error::new(ErrorKind::Limit, "an array grew too long"));
        }
        q = p;
    }
    parts.push(from_units(&input[p..])?);
    Ok(JsValue::Object(heap::new_array(parts)?))
}

/// `RequireObjectCoercible(this)` of a string method.
fn coercible(cx: &Args<'_>, name: &str) -> Result<(), Error> {
    if matches!(cx.this, JsValue::Undefined | JsValue::Null) {
        return Err(type_error(format!(
            "String.prototype.{name} called on null or undefined"
        )));
    }
    Ok(())
}

/// `replace`, `replaceAll` and `split` given a regular expression; `None`
/// when their argument is not one, for the string versions.
pub(super) fn string_method(builtin: Builtin, cx: &mut Args<'_>) -> Result<Option<JsValue>, Error> {
    if !matches!(
        builtin,
        Builtin::StringReplace | Builtin::StringReplaceAll | Builtin::StringSplit
    ) {
        return Ok(None);
    }
    let argument = cx.arg(0);
    match builtin {
        Builtin::StringReplace | Builtin::StringReplaceAll => {
            coercible(cx, builtin.name())?;
            if matches!(argument, JsValue::Undefined | JsValue::Null) {
                return Ok(None);
            }
            if builtin == Builtin::StringReplaceAll && is_regexp(&argument)? {
                let flags = cx.get(&argument, &key("flags"))?;
                if matches!(flags, JsValue::Undefined | JsValue::Null) {
                    return Err(type_error(
                        "String.prototype.replaceAll called on null or undefined",
                    ));
                }
                if !value::to_js_string(&flags)?.contains('g') {
                    return Err(type_error(
                        "String.prototype.replaceAll called with a non-global RegExp argument",
                    ));
                }
            }
            if !has_protocol(&argument)? {
                return Ok(None);
            }
            let this = cx.this.clone();
            let replace_value = cx.arg(1);
            symbol_replace(cx, &argument, &this, &replace_value).map(Some)
        }
        Builtin::StringSplit => {
            coercible(cx, "split")?;
            if !has_protocol(&argument)? {
                return Ok(None);
            }
            let this = cx.this.clone();
            let limit = cx.arg(1);
            symbol_split(cx, &argument, &this, &limit).map(Some)
        }
        _ => Ok(None),
    }
}

/// `/source/flags`, of strings in either form.
fn slashed(source: &JsValue, flags: &JsValue) -> Result<JsValue, Error> {
    if let (JsValue::String(source), JsValue::String(flags)) = (source, flags) {
        return Ok(JsValue::String(Arc::from(format!("/{source}/{flags}"))));
    }
    let slash = JsValue::string("/");
    let text = value::concat_values(&slash, source)?;
    let text = value::concat_values(&text, &slash)?;
    value::concat_values(&text, flags)
}

/// Calls a built-in of this module.
pub(super) fn call(builtin: Builtin, mut cx: Args<'_>) -> Result<JsValue, Error> {
    let this = cx.this.clone();
    match builtin {
        Builtin::RegExpConstructor => constructor(&mut cx, false),
        Builtin::RegExpExec => {
            if as_regexp(&this).is_none() {
                return Err(incompatible("exec", &this)?);
            }
            let text = value::to_string_value(&cx.arg(0))?;
            let input = input_units(&text);
            match builtin_exec(&mut cx, &this, &input)? {
                None => Ok(JsValue::Null),
                Some((regex, slots)) => match_array(&regex, &text, &input, &slots),
            }
        }
        Builtin::RegExpTest => {
            if this.as_object().is_none() {
                return Err(incompatible("test", &this)?);
            }
            let text = value::to_string_value(&cx.arg(0))?;
            let input = input_units(&text);
            Ok(JsValue::Boolean(
                regexp_exec(&mut cx, &this, &text, &input)?.is_some(),
            ))
        }
        Builtin::RegExpToString => {
            if this.as_object().is_none() {
                return Err(incompatible("toString", &this)?);
            }
            if let Some(object) = this.as_object()
                && plain(object, &flag_property_names())?
                && !heap::has_own(object, &key("source"))?
            {
                if let Some((source @ JsValue::IllFormed(_), flags)) = state(object) {
                    return slashed(&source, &JsValue::String(Arc::from(flags.text())));
                }
                return Ok(JsValue::String(to_display(&this)?));
            }
            let source = value::to_string_value(&cx.get(&this, &key("source"))?)?;
            let flags = value::to_string_value(&cx.get(&this, &key("flags"))?)?;
            slashed(&source, &flags)
        }
        Builtin::RegExpCompile => Err(unsupported("RegExp.prototype.compile is not supported")),
        Builtin::RegExpEscape => match cx.arg(0) {
            JsValue::String(text) => Ok(JsValue::String(Arc::from(escape(&text)))),
            JsValue::IllFormed(units) => Ok(JsValue::String(Arc::from(escape_units(&units)))),
            _ => Err(type_error("input argument must be a string")),
        },
        Builtin::StringMatchAll => string_match_all(&mut cx),
        Builtin::StringMatch | Builtin::StringSearch => {
            let name = builtin.name();
            coercible(&cx, name)?;
            let argument = cx.arg(0);
            let protocol =
                !matches!(argument, JsValue::Undefined | JsValue::Null) && has_protocol(&argument)?;
            let (rx, string) = if protocol {
                (argument, this)
            } else {
                let text = value::to_string_value(&this)?;
                (regexp_create(&mut cx, &argument)?, text)
            };
            if builtin == Builtin::StringMatch {
                symbol_match(&mut cx, &rx, &string)
            } else {
                symbol_search(&mut cx, &rx, &string)
            }
        }
        getter => {
            let mut get = |object: &JsValue, name: &str| cx.get(object, &key(name));
            run_getter(getter, &this, &mut get)
        }
    }
}
