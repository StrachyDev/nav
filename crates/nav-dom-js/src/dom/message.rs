// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `window.postMessage` to the same window: the `MessageEvent` it delivers
//! later, as a task, with a copy of the message, the page's origin and the
//! window as its source. The structured clone is done for the messages it
//! copies exactly here, the primitive values; the target origin is checked
//! against the page's origin, which the embedder gives with its URL
//! (docs/compilation.md, M6ao).

use std::sync::Arc;

use nav_js::{Error, HostClass, HostContext, HostValue, Member, script_error, unsupported};

use super::{DOM, Dom, EVENT, MESSAGE_EVENT, THE_WINDOW, Target, arguments_needed, class, truthy};

/// The class of `MessageEvent`, transient as events are.
pub(super) fn message_event_class() -> HostClass {
    HostClass {
        transient: true,
        ..class(
            "MessageEvent",
            Some(EVENT),
            vec![("initMessageEvent", 1)],
            vec![
                ("data", false),
                ("origin", false),
                ("lastEventId", false),
                ("source", false),
                ("ports", false),
                ("userActivation", false),
            ],
        )
    }
}

/// A `TypeError` of `postMessage`.
fn post_error(message: &str) -> Error {
    script_error(
        "TypeError",
        &format!("Failed to execute 'postMessage' on 'Window': {message}"),
    )
}

/// The serialized origin of a page at `url`, a tuple origin; `None` for
/// an opaque one, whose serialization is not checked.
pub(super) fn origin_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let origin = parsed.origin();
    origin.is_tuple().then(|| origin.ascii_serialization())
}

impl Dom {
    /// A `sequence<object>` of `postMessage`: what it holds, or Chromium's
    /// error. Only an empty one is taken further.
    fn transfer_list(
        &self,
        cx: &mut HostContext<'_>,
        value: &HostValue,
        prefix: &str,
    ) -> Result<usize, Error> {
        let is_object =
            matches!(value, HostValue::Object(_) | HostValue::Script(_)) && !cx.is_symbol(value);
        if !is_object {
            return Err(post_error(&format!(
                "{prefix}The provided value cannot be converted to a sequence."
            )));
        }
        let Some(values) = cx.iterate(value)? else {
            return Err(post_error(&format!(
                "{prefix}The object must have a callable @@iterator property."
            )));
        };
        for value in &values {
            let object = matches!(value, HostValue::Object(_) | HostValue::Script(_))
                && !cx.is_symbol(value);
            if !object {
                if !prefix.is_empty() {
                    return Err(unsupported(
                        "a `transfer` of the options of `postMessage` holding a value that is not an object is not supported yet",
                    ));
                }
                return Err(post_error("Failed to convert value to 'object'."));
            }
        }
        Ok(values.len())
    }

    /// `postMessage(message, targetOrigin, transfer)` and
    /// `postMessage(message, options)`: a second argument that is an
    /// object, `undefined` or `null` is the options (`transfer`, then
    /// `includeUserActivation`, then `targetOrigin`, `"/"` by default).
    /// The message is delivered when the target origin is `*`, `/`, or the
    /// page's origin, and dropped otherwise, as Chromium drops it.
    pub(super) fn post_message(
        &self,
        cx: &mut HostContext<'_>,
        args: &[HostValue],
    ) -> Result<HostValue, Error> {
        let Some(message) = args.first().cloned() else {
            return Err(arguments_needed("postMessage", "Window", 1, 0));
        };
        let second = args.get(1).cloned().unwrap_or(HostValue::Undefined);
        let options = match &second {
            HostValue::Undefined | HostValue::Null => true,
            HostValue::Object(_) | HostValue::Script(_) => !cx.is_symbol(&second),
            _ => false,
        };
        let (target, transfer) = if options {
            if matches!(second, HostValue::Undefined | HostValue::Null) {
                (Arc::from("/"), 0)
            } else {
                let value = cx.get(&second, "transfer")?;
                let transfer = if matches!(value, HostValue::Undefined) {
                    0
                } else {
                    self.transfer_list(
                        cx,
                        &value,
                        "Failed to read the 'transfer' property from 'StructuredSerializeOptions': ",
                    )?
                };
                if truthy(&cx.get(&second, "includeUserActivation")?) {
                    return Err(unsupported(
                        "`includeUserActivation` of `postMessage` is not supported yet: Nav has no user activation",
                    ));
                }
                let value = cx.get(&second, "targetOrigin")?;
                let target = match value {
                    HostValue::Undefined => Arc::from("/"),
                    value if cx.is_symbol(&value) => {
                        return Err(post_error(
                            "Failed to read the 'targetOrigin' property from 'WindowPostMessageOptions': Cannot convert a Symbol value to a string",
                        ));
                    }
                    value => cx.to_string(&value)?,
                };
                (target, transfer)
            }
        } else {
            if cx.is_symbol(&second) {
                return Err(post_error("Cannot convert a Symbol value to a string"));
            }
            let target = cx.to_string(&second)?;
            let transfer = match args.get(2) {
                None | Some(HostValue::Undefined) => 0,
                Some(value) => self.transfer_list(cx, value, "")?,
            };
            (target, transfer)
        };
        if transfer > 0 {
            return Err(unsupported(
                "transferring objects with `postMessage` is not supported yet",
            ));
        }
        let Some(origin) = self.url.borrow().as_deref().and_then(origin_of) else {
            return Err(unsupported(
                "`postMessage` is not supported yet: the page does not know its origin",
            ));
        };
        let deliver = match &*target {
            "*" | "/" => true,
            other => {
                // Chromium throws a `DOMException` for what is not a URL.
                let refused = || {
                    unsupported(format!(
                        "`postMessage` to the target origin `{other}` is not supported yet: it throws a DOMException, or its origin is opaque"
                    ))
                };
                if !other.is_ascii() {
                    return Err(refused());
                }
                match origin_of(other) {
                    Some(target) => target == origin,
                    None => return Err(refused()),
                }
            }
        };
        // The structured clone of the message: a primitive value is its own
        // copy; an object would be copied, its getters run, or rejected
        // with a `DOMException`.
        let data = match message {
            HostValue::Undefined
            | HostValue::Null
            | HostValue::Boolean(_)
            | HostValue::Number(_)
            | HostValue::String(_) => message,
            value if cx.is_symbol(&value) => {
                return Err(unsupported(
                    "posting a symbol throws a DOMException, which is not supported yet",
                ));
            }
            _ => {
                return Err(unsupported(
                    "posting an object with `postMessage` is not supported yet: its structured clone is not done",
                ));
            }
        };
        if deliver {
            let origin: Arc<str> = Arc::from(origin);
            cx.queue_task(move |cx| deliver_message(cx, data, origin));
        }
        Ok(HostValue::Undefined)
    }

    /// A member of `MessageEvent`, whose wrapper holds its data, its origin
    /// and its ports.
    pub(super) fn message_event_member(
        &self,
        cx: &mut HostContext<'_>,
        member: Member,
    ) -> Result<HostValue, Error> {
        let held = |cx: &mut HostContext<'_>, index: &str| -> Result<HostValue, Error> {
            let wrapper = cx
                .receiver()?
                .ok_or_else(|| unsupported("a `MessageEvent` without its wrapper"))?;
            let fields = cx.held(&wrapper)?;
            cx.get(&fields, index)
        };
        match member.name {
            "data" => held(cx, "0"),
            "origin" => held(cx, "1"),
            "ports" => held(cx, "2"),
            "lastEventId" => Ok(HostValue::String(Arc::from(""))),
            "source" => Ok(HostValue::Object(THE_WINDOW)),
            "userActivation" => Ok(HostValue::Null),
            name => Err(unsupported(format!(
                "`{name}` of `MessageEvent` is not supported yet"
            ))),
        }
    }
}

/// The task of a message: a trusted `message` event at the window, which
/// neither bubbles nor may be canceled, the browser firing it.
fn deliver_message(
    cx: &mut HostContext<'_>,
    data: HostValue,
    origin: Arc<str>,
) -> Result<(), Error> {
    let Some(dom) = DOM.with(|dom| dom.borrow().clone()) else {
        return Ok(());
    };
    let (event, handle) = dom.make_event(cx, MESSAGE_EVENT, "message", true, false, false, true)?;
    // `ports` is one frozen array for the event's life.
    let ports = cx.new_frozen_array(Vec::new())?;
    let fields = cx.new_array(vec![data, HostValue::String(origin), ports])?;
    cx.hold(&HostValue::Script(handle), fields)?;
    dom.as_embedder(|| dom.dispatch(cx, Target::Window, event, handle))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::origin_of;

    #[test]
    fn origins_are_serialized_as_chromium_does() {
        for (url, origin) in [
            (
                "http://localhost:8765/oracle/blank.html",
                Some("http://localhost:8765"),
            ),
            ("HTTP://LOCALHOST:8765", Some("http://localhost:8765")),
            ("https://www.youtube.com/", Some("https://www.youtube.com")),
            (
                "https://www.youtube.com:443/x",
                Some("https://www.youtube.com"),
            ),
            ("http://localhost:8765:80", None),
            ("file:///C:/page.html", None),
            ("data:text/plain,a", None),
            ("bad", None),
            ("", None),
        ] {
            assert_eq!(origin_of(url).as_deref(), origin, "{url}");
        }
    }
}
