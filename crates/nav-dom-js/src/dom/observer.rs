// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `IntersectionObserver` and `IntersectionObserverEntry`, as feature
//! detection and the constructor see them: an observer is made with
//! Chromium's checks of its callback and options, and answers what an
//! observer that observes nothing answers. Delivering entries needs the
//! layout of the page, which scripts do not have yet: `observe` of an
//! element is refused, and no entry is ever made (docs/compilation.md,
//! M6am).

use std::sync::Arc;

use nav_dom::NodeData;
use nav_js::{
    Access, Error, HostClass, HostContext, HostObject, HostValue, Member, script_error, unsupported,
};

use super::{
    Dom, INTERSECTION_OBSERVER, arguments_needed, class, is_element, is_node_class, node_id,
};

/// An observer: what its options made of it.
pub(super) struct Observer {
    root: HostValue,
    root_margin: String,
    scroll_margin: String,
    thresholds: Vec<f64>,
    delay: f64,
    track_visibility: bool,
}

/// The classes of `IntersectionObserver`, whose objects are transient, and
/// of `IntersectionObserverEntry`, whose members are all refused.
pub(super) fn classes() -> Vec<HostClass> {
    vec![
        HostClass {
            transient: true,
            ..class(
                "IntersectionObserver",
                None,
                vec![
                    ("observe", 1),
                    ("unobserve", 1),
                    ("disconnect", 0),
                    ("takeRecords", 0),
                ],
                vec![
                    ("root", false),
                    ("rootMargin", false),
                    ("scrollMargin", false),
                    ("thresholds", false),
                    ("delay", false),
                    ("trackVisibility", false),
                ],
            )
        },
        class("IntersectionObserverEntry", None, vec![], vec![]),
    ]
}

/// A `TypeError` of the constructor.
fn construct_error(message: &str) -> Error {
    script_error(
        "TypeError",
        &format!("Failed to construct 'IntersectionObserver': {message}"),
    )
}

/// A `TypeError` reading member `member` of the options.
fn option_error(member: &str, message: &str) -> Error {
    construct_error(&format!(
        "Failed to read the '{member}' property from 'IntersectionObserverInit': {message}"
    ))
}

/// A margin Nav refuses: the others throw a `DOMException`, or take a
/// syntax whose serialization is not checked against Chromium.
fn refused_margin(member: &str, text: &str) -> Error {
    unsupported(format!(
        "the `{member}` `{text}` of `IntersectionObserver` is not supported yet: it throws a DOMException, or its syntax is not checked"
    ))
}

/// One length of a margin, as Chromium serializes it: pixels floored to a
/// whole number, percents with six significant digits. Nav takes plain
/// decimals only (a sign, digits, a point; no exponent), units in any
/// case, whole pixels below 2^24 and others with at most two decimals
/// below 65536 (where Chromium's single-precision floor and the exact one
/// agree), percents with at most six significant digits, from 0.0001 to
/// below a million (where they print without an exponent); `None` for
/// anything else.
fn length(token: &str, scroll: bool) -> Option<String> {
    let lower = token.to_ascii_lowercase();
    let (number, percent) = match lower.strip_suffix("px") {
        Some(number) => (number, false),
        None => (lower.strip_suffix('%')?, true),
    };
    let (negative, digits) = match number.as_bytes().first() {
        Some(b'-') => (true, &number[1..]),
        Some(b'+') => (false, &number[1..]),
        _ => (false, number),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if (whole.is_empty() && fraction.is_empty())
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || (digits.contains('.') && fraction.is_empty())
    {
        return None;
    }
    let whole = whole.trim_start_matches('0');
    let fraction = fraction.trim_end_matches('0');
    let zero = whole.is_empty() && fraction.is_empty();
    if !percent {
        if fraction.len() > 2 || whole.len() > 8 {
            return None;
        }
        let integer: i64 = if whole.is_empty() {
            0
        } else {
            whole.parse().ok()?
        };
        let limit = if fraction.is_empty() {
            16_777_216
        } else {
            65_536
        };
        if integer >= limit {
            return None;
        }
        let floored = if negative {
            -(integer + i64::from(!fraction.is_empty()))
        } else {
            integer
        };
        return Some(format!("{floored}px"));
    }
    if zero {
        // `-0%` is not checked; a zero scroll margin serializes in pixels.
        if negative {
            return None;
        }
        return Some(if scroll { "0px" } else { "0%" }.to_owned());
    }
    let significant = format!("{whole}{fraction}");
    let significant = significant.trim_start_matches('0');
    if significant.len() > 6 || whole.len() > 6 {
        return None;
    }
    // At least 0.0001: at most three zeros after the point before a digit.
    if whole.is_empty() && fraction.bytes().take_while(|b| *b == b'0').count() > 3 {
        return None;
    }
    let sign = if negative { "-" } else { "" };
    let whole = if whole.is_empty() { "0" } else { whole };
    Some(if fraction.is_empty() {
        format!("{sign}{whole}%")
    } else {
        format!("{sign}{whole}.{fraction}%")
    })
}

/// A margin, `rootMargin` or `scrollMargin`: one to four lengths separated
/// by white space, as CSS gives the sides of a box (top, right, bottom,
/// left), serialized with all four.
fn margin(text: &str, scroll: bool) -> Option<String> {
    let tokens: Vec<&str> = text
        .split([' ', '\t', '\n', '\r', '\u{c}'])
        .filter(|token| !token.is_empty())
        .collect();
    let mut lengths = Vec::with_capacity(4);
    for token in &tokens {
        lengths.push(length(token, scroll)?);
    }
    let sides = match lengths.as_slice() {
        [] => vec!["0px".to_owned(); 4],
        [all] => vec![all.clone(); 4],
        [vertical, horizontal] => vec![
            vertical.clone(),
            horizontal.clone(),
            vertical.clone(),
            horizontal.clone(),
        ],
        [top, horizontal, bottom] => vec![
            top.clone(),
            horizontal.clone(),
            bottom.clone(),
            horizontal.clone(),
        ],
        [top, right, bottom, left] => {
            vec![top.clone(), right.clone(), bottom.clone(), left.clone()]
        }
        _ => return None,
    };
    Some(sides.join(" "))
}

/// A `double` of the options: `ToNumber`, a symbol and a value that is not
/// finite throwing Chromium's errors.
fn finite(cx: &mut HostContext<'_>, value: &HostValue, member: &str) -> Result<f64, Error> {
    if cx.is_symbol(value) {
        return Err(option_error(
            member,
            "Cannot convert a Symbol value to a number",
        ));
    }
    let number = cx.to_number(value)?;
    if !number.is_finite() {
        return Err(option_error(
            member,
            "The provided double value is non-finite.",
        ));
    }
    Ok(number)
}

impl Dom {
    /// Whether `value` is an element, or the document, for `root`, and the
    /// node it stands for.
    fn element_or_document(&self, value: &HostValue) -> Option<(nav_dom::NodeId, bool)> {
        let HostValue::Object(object) = value else {
            return None;
        };
        if !is_node_class(object.class) {
            return None;
        }
        let node = node_id(*object)?;
        let document = self.document.borrow();
        let element = is_element(&document, node);
        let root = matches!(
            document.node(node).map(nav_dom::Node::data),
            Some(NodeData::Document)
        );
        (element || root).then_some((node, element))
    }

    /// `new IntersectionObserver(callback, options)`: the callback, then
    /// the options in their order (`delay`, `root`, `rootMargin`,
    /// `scrollMargin`, `threshold`, `trackVisibility`), then the margins
    /// parsed and the thresholds checked.
    pub(super) fn construct_observer(
        &self,
        cx: &mut HostContext<'_>,
        args: &[HostValue],
    ) -> Result<HostValue, Error> {
        let Some(callback) = args.first() else {
            return Err(construct_error("1 argument required, but only 0 present."));
        };
        if !matches!(callback, HostValue::Script(handle) if cx.is_function(*handle)) {
            return Err(construct_error("parameter 1 is not of type 'Function'."));
        }
        let options = args.get(1).cloned().unwrap_or(HostValue::Undefined);
        let mut delay = 0.0;
        let mut root = HostValue::Null;
        let mut root_margin = Arc::from("0px");
        let mut scroll_margin = Arc::from("0px");
        let mut thresholds = vec![0.0];
        let mut track_visibility = false;
        match &options {
            HostValue::Undefined | HostValue::Null => {}
            HostValue::Object(_) | HostValue::Script(_) if !cx.is_symbol(&options) => {
                let value = cx.get(&options, "delay")?;
                if !matches!(value, HostValue::Undefined) {
                    let number = finite(cx, &value, "delay")?.trunc();
                    if number.abs() >= 9_007_199_254_740_992.0 {
                        return Err(unsupported(
                            "a `delay` of `IntersectionObserver` beyond 2^53 is not supported yet",
                        ));
                    }
                    delay = number + 0.0;
                }
                let value = cx.get(&options, "root")?;
                match value {
                    HostValue::Undefined | HostValue::Null => {}
                    value if self.element_or_document(&value).is_some() => root = value,
                    _ => {
                        return Err(option_error(
                            "root",
                            "The provided value is not of type '(Document or Element)'.",
                        ));
                    }
                }
                for (member, slot) in [
                    ("rootMargin", &mut root_margin),
                    ("scrollMargin", &mut scroll_margin),
                ] {
                    let value = cx.get(&options, member)?;
                    if matches!(value, HostValue::Undefined) {
                        continue;
                    }
                    if cx.is_symbol(&value) {
                        return Err(unsupported(format!(
                            "a symbol as the `{member}` of `IntersectionObserver` is not supported yet"
                        )));
                    }
                    *slot = cx.to_string(&value)?;
                }
                let value = cx.get(&options, "threshold")?;
                if !matches!(value, HostValue::Undefined) {
                    // `(double or sequence<double>)`.
                    let listed = match &value {
                        HostValue::Object(_) | HostValue::Script(_) if !cx.is_symbol(&value) => {
                            cx.iterate(&value)?
                        }
                        _ => None,
                    };
                    thresholds = match listed {
                        Some(values) => {
                            let mut numbers = Vec::with_capacity(values.len());
                            for value in &values {
                                numbers.push(finite(cx, value, "threshold")?);
                            }
                            if numbers.is_empty() {
                                numbers.push(0.0);
                            }
                            numbers
                        }
                        None => vec![finite(cx, &value, "threshold")?],
                    };
                }
                let value = cx.get(&options, "trackVisibility")?;
                track_visibility = super::truthy(&value);
            }
            _ => {
                return Err(construct_error(
                    "The provided value is not of type 'IntersectionObserverInit'.",
                ));
            }
        }
        let root_margin = margin(&root_margin, false)
            .ok_or_else(|| refused_margin("rootMargin", &root_margin))?;
        let scroll_margin = margin(&scroll_margin, true)
            .ok_or_else(|| refused_margin("scrollMargin", &scroll_margin))?;
        if track_visibility && delay < 100.0 {
            return Err(unsupported(
                "`trackVisibility` of `IntersectionObserver` with a `delay` below 100 throws a DOMException, which is not supported yet",
            ));
        }
        // Thresholds are kept in single precision, then checked.
        let mut thresholds: Vec<f64> = thresholds
            .into_iter()
            .map(|value| f64::from(value as f32) + 0.0)
            .collect();
        if thresholds.iter().any(|value| !(0.0..=1.0).contains(value)) {
            return Err(script_error(
                "RangeError",
                "Failed to construct 'IntersectionObserver': Threshold values must be numbers between 0 and 1",
            ));
        }
        thresholds.sort_by(f64::total_cmp);
        let id = self.next_observer.get();
        self.next_observer.set(id + 1);
        self.observers.borrow_mut().insert(
            id,
            Observer {
                root,
                root_margin,
                scroll_margin,
                thresholds,
                delay,
                track_visibility,
            },
        );
        let handle = cx.wrap(HostObject {
            class: INTERSECTION_OBSERVER,
            id,
        })?;
        Ok(HostValue::Script(handle))
    }

    /// A member of `IntersectionObserver`, on observer `id`.
    pub(super) fn observer_member(
        &self,
        cx: &mut HostContext<'_>,
        member: Member,
        id: u64,
        args: &[HostValue],
    ) -> Result<HostValue, Error> {
        if member.access == Access::Call {
            return match member.name {
                "observe" | "unobserve" => {
                    let Some(target) = args.first() else {
                        return Err(arguments_needed(member.name, "IntersectionObserver", 1, 0));
                    };
                    if !matches!(self.element_or_document(target), Some((_, true))) {
                        return Err(script_error(
                            "TypeError",
                            &format!(
                                "Failed to execute '{}' on 'IntersectionObserver': parameter 1 is not of type 'Element'.",
                                member.name
                            ),
                        ));
                    }
                    if member.name == "observe" {
                        return Err(unsupported(
                            "`observe` of `IntersectionObserver` is not supported yet: delivering entries needs the layout of the page, which scripts do not have yet",
                        ));
                    }
                    // Nothing is observed: there is nothing to stop.
                    Ok(HostValue::Undefined)
                }
                "disconnect" => Ok(HostValue::Undefined),
                // Nothing is observed: no entry waits.
                _ => cx.new_array(Vec::new()),
            };
        }
        let (value, thresholds) = {
            let observers = self.observers.borrow();
            let observer = observers
                .get(&id)
                .ok_or_else(|| unsupported("an observer the page forgot"))?;
            let value = match member.name {
                "root" => observer.root.clone(),
                "rootMargin" => HostValue::String(Arc::from(observer.root_margin.as_str())),
                "scrollMargin" => HostValue::String(Arc::from(observer.scroll_margin.as_str())),
                "delay" => HostValue::Number(observer.delay),
                "trackVisibility" => HostValue::Boolean(observer.track_visibility),
                _ => HostValue::Undefined,
            };
            (value, observer.thresholds.clone())
        };
        if member.name == "thresholds" {
            // A new frozen array each time, as Chromium gives it.
            return cx.new_frozen_array(thresholds.into_iter().map(HostValue::Number).collect());
        }
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::margin;

    #[test]
    fn margins_serialize_as_in_chromium_or_are_refused() {
        for (text, root, scroll) in [
            ("", Some("0px 0px 0px 0px"), Some("0px 0px 0px 0px")),
            ("1.5px", Some("1px 1px 1px 1px"), Some("1px 1px 1px 1px")),
            (
                "-1.5px 2px",
                Some("-2px 2px -2px 2px"),
                Some("-2px 2px -2px 2px"),
            ),
            ("-0px", Some("0px 0px 0px 0px"), Some("0px 0px 0px 0px")),
            (
                "-0.5px",
                Some("-1px -1px -1px -1px"),
                Some("-1px -1px -1px -1px"),
            ),
            (
                ".5PX 1px 2px",
                Some("0px 1px 2px 1px"),
                Some("0px 1px 2px 1px"),
            ),
            (
                "00.10%",
                Some("0.1% 0.1% 0.1% 0.1%"),
                Some("0.1% 0.1% 0.1% 0.1%"),
            ),
            ("0%", Some("0% 0% 0% 0%"), Some("0px 0px 0px 0px")),
            (
                "+12.3456% 0.0001%",
                Some("12.3456% 0.0001% 12.3456% 0.0001%"),
                Some("12.3456% 0.0001% 12.3456% 0.0001%"),
            ),
            ("1e2px", None, None),
            ("0", None, None),
            ("10 px", None, None),
            ("1px 2px 3px 4px 5px", None, None),
            ("1.234px", None, None),
            (
                "99999px",
                Some("99999px 99999px 99999px 99999px"),
                Some("99999px 99999px 99999px 99999px"),
            ),
            ("65536.5px", None, None),
            ("16777216px", None, None),
            ("12.34567%", None, None),
            ("0.00001%", None, None),
            ("-0%", None, None),
            ("1.%", None, None),
            ("calc(1px)", None, None),
        ] {
            assert_eq!(margin(text, false).as_deref(), root, "{text}");
            assert_eq!(margin(text, true).as_deref(), scroll, "{text}");
        }
    }
}
