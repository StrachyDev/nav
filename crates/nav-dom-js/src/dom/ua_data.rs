// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `navigator.userAgentData`, the User-Agent Client Hints of a secure
//! context: what Nav is, with Chromium's shape, from what the embedder
//! says of the browser; what Nav cannot answer honestly is refused
//! (docs/compilation.md, M6al).

use std::sync::Arc;

use nav_js::{
    Error, HostClass, HostContext, HostObject, HostValue, Member, script_error, unsupported,
};

use super::{Dom, NAVIGATOR_UA_DATA, arguments_needed, class};

/// The class of `NavigatorUAData`. Each read of `navigator.userAgentData`
/// makes a new one, as in Chromium; it has no state of its own.
pub(super) fn ua_data_class() -> HostClass {
    HostClass {
        transient: true,
        promising: vec!["getHighEntropyValues"],
        ..class(
            "NavigatorUAData",
            None,
            vec![("getHighEntropyValues", 1), ("toJSON", 0)],
            vec![("brands", false), ("mobile", false), ("platform", false)],
        )
    }
}

/// The platform's brand, as the User-Agent Client Hints name it: Windows,
/// where Chromium's value was checked; refused elsewhere, as
/// `navigator.platform` is (M6ah).
fn platform() -> Result<&'static str, Error> {
    if cfg!(windows) {
        Ok("Windows")
    } else {
        Err(unsupported(
            "`platform` of `NavigatorUAData` is not supported yet on this system: Chromium's value there is not checked",
        ))
    }
}

/// What a high-entropy hint says of Nav, when Nav can say it honestly.
#[derive(Clone)]
enum Hint {
    Text(&'static str, Arc<str>),
    Flag(&'static str, bool),
    /// `fullVersionList`: the brands with their full versions.
    FullVersions,
}

/// The value of hint `name`, or why Nav refuses it; `None` for a name that
/// is not a hint, which Chromium ignores.
fn hint(name: &str, brand: &crate::Brand) -> Option<Result<Hint, Error>> {
    let refused = |why: &str| {
        Some(Err(unsupported(format!(
            "the hint `{name}` of `getHighEntropyValues` is not supported yet: {why}"
        ))))
    };
    // Windows, where Chromium's values were checked, in a 64-bit build.
    let checked = cfg!(windows);
    let sixty_four = cfg!(target_pointer_width = "64");
    match name {
        // An x86 build may run on an ARM processor, emulated, where
        // Chromium names the processor; Chromium's value for an ARM one is
        // not checked.
        "architecture" => {
            refused("Nav cannot tell whether its processor runs x86 code natively or emulates it")
        }
        // A 64-bit build runs on a 64-bit processor, and is never a 32-bit
        // process on a 64-bit Windows.
        "bitness" if checked && sixty_four => Some(Ok(Hint::Text("bitness", Arc::from("64")))),
        "wow64" if checked && sixty_four => Some(Ok(Hint::Flag("wow64", false))),
        "bitness" | "wow64" => refused(
            "a 32-bit build cannot tell the bitness of its system, and Chromium's values off Windows are not checked",
        ),
        // Chromium names no device model on Windows.
        "model" if checked => Some(Ok(Hint::Text("model", Arc::from("")))),
        "model" => refused("Chromium's value on this system is not checked"),
        "uaFullVersion" => Some(Ok(Hint::Text(
            "uaFullVersion",
            Arc::from(brand.version.as_str()),
        ))),
        "fullVersionList" => Some(Ok(Hint::FullVersions)),
        "platformVersion" => refused(
            "the version of the system would come from a query of the system Nav does not make",
        ),
        "formFactors" => refused("Nav does not know the form of the device it runs on"),
        _ => None,
    }
}

/// The significant version of a brand: its full version up to the first
/// dot.
fn significant(version: &str) -> &str {
    version.split('.').next().unwrap_or(version)
}

/// A brand as the lists give it: `{brand, version}`, with its significant
/// version, or its full version.
fn brand_entry(
    cx: &mut HostContext<'_>,
    brand: &crate::Brand,
    full: bool,
) -> Result<HostValue, Error> {
    let version = if full {
        brand.version.as_str()
    } else {
        significant(&brand.version)
    };
    cx.new_object(vec![
        ("brand", HostValue::String(Arc::from(brand.name.as_str()))),
        ("version", HostValue::String(Arc::from(version))),
    ])
}

/// A list of brands: Nav's only, with no made-up brand (Chromium adds one
/// to keep sites from matching the list).
fn brand_list(
    cx: &mut HostContext<'_>,
    brand: &crate::Brand,
    full: bool,
) -> Result<HostValue, Error> {
    let entry = brand_entry(cx, brand, full)?;
    cx.new_array(vec![entry])
}

impl Dom {
    /// The brand the embedder gave, or a refusal of `what`.
    fn brand(&self, what: &str) -> Result<crate::Brand, Error> {
        self.navigator
            .borrow()
            .as_ref()
            .and_then(|navigator| navigator.brand.clone())
            .ok_or_else(|| {
                unsupported(format!(
                    "{what} is not supported yet: the embedder did not give the browser's brand"
                ))
            })
    }

    /// `navigator.userAgentData`: a new object each time, in a secure
    /// context. In another, the page took the member away when it learned
    /// its URL.
    pub(super) fn user_agent_data(&self, cx: &mut HostContext<'_>) -> Result<HostValue, Error> {
        match self.secure_context() {
            Some(true) => Ok(HostValue::Script(cx.wrap(HostObject {
                class: NAVIGATOR_UA_DATA,
                id: 0,
            })?)),
            _ => Err(unsupported(
                "`userAgentData` of `Navigator` is not supported yet: the page does not know that it is a secure context",
            )),
        }
    }

    /// A member of `NavigatorUAData`.
    pub(super) fn ua_data_member(
        &self,
        cx: &mut HostContext<'_>,
        member: Member,
        args: &[HostValue],
    ) -> Result<HostValue, Error> {
        match member.name {
            // A new frozen array each time, of objects that are not.
            "brands" => {
                let brand = self.brand("`brands` of `NavigatorUAData`")?;
                let entry = brand_entry(cx, &brand, false)?;
                cx.new_frozen_array(vec![entry])
            }
            "mobile" => Ok(HostValue::Boolean(false)),
            "platform" => Ok(HostValue::String(Arc::from(platform()?))),
            "toJSON" => {
                let brand = self.brand("`toJSON` of `NavigatorUAData`")?;
                let platform = platform()?;
                let brands = brand_list(cx, &brand, false)?;
                cx.new_object(vec![
                    ("brands", brands),
                    ("mobile", HostValue::Boolean(false)),
                    ("platform", HostValue::String(Arc::from(platform))),
                ])
            }
            _ => self.high_entropy_values(cx, args),
        }
    }

    /// `getHighEntropyValues(hints)`: the hints asked for, with `brands`,
    /// `mobile` and `platform`, in an object made, and the promise
    /// resolved, by a task the call queues, as Chromium does. What it
    /// throws becomes a rejection (the class lists it as promising).
    fn high_entropy_values(
        &self,
        cx: &mut HostContext<'_>,
        args: &[HostValue],
    ) -> Result<HostValue, Error> {
        let error = |message: &str| {
            script_error(
                "TypeError",
                &format!(
                    "Failed to execute 'getHighEntropyValues' on 'NavigatorUAData': {message}"
                ),
            )
        };
        let Some(hints) = args.first() else {
            return Err(arguments_needed(
                "getHighEntropyValues",
                "NavigatorUAData",
                1,
                0,
            ));
        };
        // `sequence<DOMString>`.
        let is_object =
            matches!(hints, HostValue::Object(_) | HostValue::Script(_)) && !cx.is_symbol(hints);
        if !is_object {
            return Err(error(
                "The provided value cannot be converted to a sequence.",
            ));
        }
        let Some(values) = cx.iterate(hints)? else {
            return Err(error(
                "The object must have a callable @@iterator property.",
            ));
        };
        let mut names = Vec::with_capacity(values.len());
        for value in &values {
            if cx.is_symbol(value) {
                return Err(error("Cannot convert a Symbol value to a string"));
            }
            names.push(cx.to_string(value)?);
        }
        let brand = self.brand("`getHighEntropyValues` of `NavigatorUAData`")?;
        let platform = platform()?;
        let mut asked: Vec<Hint> = Vec::new();
        for name in &names {
            if let Some(found) = hint(name, &brand) {
                asked.push(found?);
            }
        }
        let promise = cx.new_promise()?;
        cx.keep(promise);
        cx.queue_task(move |cx| {
            let mut entries: Vec<(&'static str, HostValue)> = Vec::new();
            for found in asked {
                let entry = match found {
                    Hint::Text(key, text) => (key, HostValue::String(text)),
                    Hint::Flag(key, flag) => (key, HostValue::Boolean(flag)),
                    Hint::FullVersions => ("fullVersionList", brand_list(cx, &brand, true)?),
                };
                if !entries.iter().any(|(key, _)| *key == entry.0) {
                    entries.push(entry);
                }
            }
            entries.push(("brands", brand_list(cx, &brand, false)?));
            entries.push(("mobile", HostValue::Boolean(false)));
            entries.push(("platform", HostValue::String(Arc::from(platform))));
            // A dictionary becomes an object with its members in order.
            entries.sort_by_key(|(key, _)| *key);
            let values = cx.new_object(entries)?;
            let result = cx.resolve(promise, values);
            cx.release(promise);
            result
        });
        Ok(HostValue::Script(promise))
    }
}
