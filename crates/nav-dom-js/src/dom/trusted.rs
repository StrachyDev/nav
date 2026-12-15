// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Trusted Types: `window.trustedTypes`, the policies it makes, and the
//! `TrustedHTML`, `TrustedScript` and `TrustedScriptURL` values they make,
//! in a page whose Content-Security-Policy does not require them, which is
//! every page here: Nav reads no such policy. The sinks then take strings
//! and these values alike, a value giving its own string where Chromium's
//! interface takes it (`innerHTML`, `setAttribute`); the default policy is
//! never asked.

use std::collections::HashMap;
use std::sync::Arc;

use nav_dom::{HTML_NAMESPACE, NodeData};
use nav_js::{
    Access, Error, ErrorKind, Handle, HostClass, HostContext, HostObject, HostValue, Member,
    script_error, unsupported,
};

use super::{
    Dom, TRUSTED_HTML, TRUSTED_SCRIPT, TRUSTED_SCRIPT_URL, TRUSTED_TYPE_POLICY,
    TRUSTED_TYPE_POLICY_FACTORY, arguments_needed, class,
};

/// `trustedTypes`, one object for the page's life.
pub(super) const THE_FACTORY: HostObject = HostObject {
    class: TRUSTED_TYPE_POLICY_FACTORY,
    id: 0,
};

/// The classes of the three kinds of trusted values.
pub(super) const ANY: &[u32] = &[TRUSTED_HTML, TRUSTED_SCRIPT, TRUSTED_SCRIPT_URL];

/// A policy: its name and the callbacks its options gave, kept for the
/// page's life, as the policy is (its wrapper is kept like a node's).
struct Policy {
    name: Arc<str>,
    html: Option<Handle>,
    script: Option<Handle>,
    url: Option<Handle>,
}

/// The policies made, the default one, and the values made, which are
/// transient: the scripts' letting go of one forgets it.
#[derive(Default)]
pub(super) struct Trusted {
    policies: Vec<Policy>,
    default: Option<u64>,
    values: HashMap<u64, Arc<str>>,
    next_value: u64,
    /// `emptyHTML` and `emptyScript`, each one object once made.
    empty_html: Option<Handle>,
    empty_script: Option<Handle>,
    /// What the page's Content-Security-Policies say of Trusted Types, as
    /// far as they were seen: those of the response, then those of the
    /// `<meta>` elements of the head, which stay once seen.
    restrictions: Restrictions,
}

impl Trusted {
    pub(super) fn release(&mut self, id: u64) {
        self.values.remove(&id);
    }
}

/// What Content-Security-Policies say of Trusted Types. Nav enforces no
/// policy: what these directives change is refused rather than ignored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Restrictions {
    /// A policy has `require-trusted-types-for`: a sink given anything
    /// but its trusted value would ask the default policy, throw, or
    /// report a violation.
    pub(super) required: bool,
    /// A policy has `trusted-types`: it lists the names `createPolicy`
    /// may take.
    pub(super) names: bool,
}

impl Restrictions {
    /// What the policies of one header value, or of a `<meta>` element's
    /// `content`, say: policies by commas, directives by semicolons, each
    /// named by its first token in ASCII lowercase. Any value of
    /// `require-trusted-types-for` counts, `'script'` being the only one.
    pub(super) fn of(text: &str) -> Restrictions {
        let mut found = Restrictions::default();
        for directive in text.split([',', ';']) {
            let name = directive
                .split_ascii_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            match name.as_str() {
                "require-trusted-types-for" => found.required = true,
                "trusted-types" => found.names = true,
                _ => {}
            }
        }
        found
    }

    pub(super) fn add(&mut self, other: Restrictions) {
        self.required |= other.required;
        self.names |= other.names;
    }
}

/// The trusted value an attribute of an element named `element` would
/// want under `require-trusted-types-for`, after Chromium's
/// `trustedTypes.getTypeMapping()`: the sources of scripts and frames,
/// and every event handler (Chromium wants a `TrustedScript` for the
/// handlers it knows; any name starting with `on` is taken here, which
/// refuses a little more). Names are in ASCII lowercase.
fn attribute_sink(element: &str, attribute: &str) -> Option<u32> {
    if attribute.starts_with("on") {
        return Some(TRUSTED_SCRIPT);
    }
    match (element, attribute) {
        ("iframe", "srcdoc") => Some(TRUSTED_HTML),
        ("embed", "src")
        | ("object", "codebase" | "data")
        | ("script", "src" | "href" | "xlink:href") => Some(TRUSTED_SCRIPT_URL),
        _ => None,
    }
}

/// Whether `class` is one of Trusted Types.
pub(super) fn is_class(class: u32) -> bool {
    matches!(
        class,
        TRUSTED_TYPE_POLICY_FACTORY
            | TRUSTED_TYPE_POLICY
            | TRUSTED_HTML
            | TRUSTED_SCRIPT
            | TRUSTED_SCRIPT_URL
    )
}

/// Whether objects of `class` are trusted values.
pub(super) fn is_value_class(class: u32) -> bool {
    ANY.contains(&class)
}

/// The classes of Trusted Types, in the order of their numbers.
pub(super) fn classes() -> Vec<HostClass> {
    let value = |name| HostClass {
        transient: true,
        ..class(name, None, vec![("toJSON", 0), ("toString", 0)], vec![])
    };
    vec![
        // `getAttributeType`, `getPropertyType` and `getTypeMapping` are
        // refused: they answer from tables of the sinks that need trusted
        // values, which Nav does not have.
        class(
            "TrustedTypePolicyFactory",
            None,
            vec![
                ("createPolicy", 1),
                ("isHTML", 1),
                ("isScript", 1),
                ("isScriptURL", 1),
            ],
            vec![
                ("emptyHTML", false),
                ("emptyScript", false),
                ("defaultPolicy", false),
            ],
        ),
        class(
            "TrustedTypePolicy",
            None,
            vec![
                ("createHTML", 1),
                ("createScript", 1),
                ("createScriptURL", 1),
            ],
            vec![("name", false)],
        ),
        value("TrustedHTML"),
        value("TrustedScript"),
        value("TrustedScriptURL"),
    ]
}

/// The names Chromium gives a kind of trusted value: the policy's method
/// and the callback type of its option.
fn kind_names(class: u32) -> (&'static str, &'static str) {
    match class {
        TRUSTED_HTML => ("createHTML", "CreateHTMLCallback"),
        TRUSTED_SCRIPT => ("createScript", "CreateScriptCallback"),
        _ => ("createScriptURL", "CreateScriptURLCallback"),
    }
}

/// A `TypeError` of `createPolicy`.
fn create_policy_error(message: &str) -> Error {
    script_error(
        "TypeError",
        &format!("Failed to execute 'createPolicy' on 'TrustedTypePolicyFactory': {message}"),
    )
}

impl Dom {
    /// What the page's Content-Security-Policies say of Trusted Types: the
    /// response's, and those of the `<meta http-equiv>` elements that are
    /// children of the head now or were when last looked at, as Chromium
    /// applies such an element once inserted, and only there.
    pub(super) fn restrictions(&self) -> Restrictions {
        let mut seen = Restrictions::default();
        {
            let document = self.document.borrow();
            let head = super::document_element(&document)
                .and_then(|root| super::child_named(&document, root, "head"));
            if let Some(head) = head {
                for child in document.children(head) {
                    let Some(NodeData::Element(element)) =
                        document.node(child).map(nav_dom::Node::data)
                    else {
                        continue;
                    };
                    let policy = element.namespace() == HTML_NAMESPACE
                        && element.name() == "meta"
                        && element.attribute("http-equiv").is_some_and(|kind| {
                            kind.trim().eq_ignore_ascii_case("content-security-policy")
                        });
                    if let Some(content) = element.attribute("content").filter(|_| policy) {
                        seen.add(Restrictions::of(content));
                    }
                }
            }
        }
        let mut trusted = self.trusted.borrow_mut();
        trusted.restrictions.add(seen);
        trusted.restrictions
    }

    /// Notes what the response's policies say.
    pub(super) fn restrict(&self, restrictions: Restrictions) {
        self.trusted.borrow_mut().restrictions.add(restrictions);
    }

    /// Refuses `value` for a sink that wants a trusted value of `class`
    /// when a policy requires Trusted Types and `value` is not one:
    /// Chromium would ask the default policy, throw, or report.
    pub(super) fn check_sink(
        &self,
        cx: &HostContext<'_>,
        value: &HostValue,
        class: u32,
        sink: &str,
    ) -> Result<(), Error> {
        let matching = cx
            .host_object(value)
            .is_some_and(|object| object.class == class);
        if !matching && self.restrictions().required {
            let wanted = match class {
                TRUSTED_HTML => "TrustedHTML",
                TRUSTED_SCRIPT => "TrustedScript",
                _ => "TrustedScriptURL",
            };
            return Err(unsupported(format!(
                "{sink} with anything but a `{wanted}`, in a page whose Content-Security-Policy requires Trusted Types, is not supported yet"
            )));
        }
        Ok(())
    }

    /// [`Dom::check_sink`] for `setAttribute(name, value)` on `element`,
    /// whose attribute name is already in the case it is set in.
    pub(super) fn check_attribute_sink(
        &self,
        cx: &HostContext<'_>,
        element: nav_dom::NodeId,
        name: &str,
        value: &HostValue,
    ) -> Result<(), Error> {
        let local = {
            let document = self.document.borrow();
            match document.node(element).map(nav_dom::Node::data) {
                Some(NodeData::Element(data)) => data.name().to_ascii_lowercase(),
                _ => return Ok(()),
            }
        };
        match attribute_sink(&local, &name.to_ascii_lowercase()) {
            Some(class) => self.check_sink(cx, value, class, &format!("`setAttribute('{name}')`")),
            None => Ok(()),
        }
    }

    /// The string of `value` if it is a trusted value of one of `classes`.
    pub(super) fn trusted_data(
        &self,
        cx: &HostContext<'_>,
        value: &HostValue,
        classes: &[u32],
    ) -> Option<Arc<str>> {
        let object = cx.host_object(value)?;
        if !classes.contains(&object.class) {
            return None;
        }
        self.trusted.borrow().values.get(&object.id).cloned()
    }

    /// A new trusted value of `class` holding `data`.
    fn new_trusted(
        &self,
        cx: &mut HostContext<'_>,
        class: u32,
        data: Arc<str>,
    ) -> Result<Handle, Error> {
        let id = {
            let mut trusted = self.trusted.borrow_mut();
            let id = trusted.next_value;
            trusted.next_value += 1;
            trusted.values.insert(id, data);
            id
        };
        cx.wrap(HostObject { class, id })
    }

    /// `emptyHTML` or `emptyScript`: one value, made the first time.
    fn empty_trusted(&self, cx: &mut HostContext<'_>, class: u32) -> Result<HostValue, Error> {
        let kept = {
            let trusted = self.trusted.borrow();
            if class == TRUSTED_HTML {
                trusted.empty_html
            } else {
                trusted.empty_script
            }
        };
        if let Some(handle) = kept {
            return Ok(HostValue::Script(handle));
        }
        let handle = self.new_trusted(cx, class, Arc::from(""))?;
        cx.keep(handle);
        let mut trusted = self.trusted.borrow_mut();
        if class == TRUSTED_HTML {
            trusted.empty_html = Some(handle);
        } else {
            trusted.empty_script = Some(handle);
        }
        Ok(HostValue::Script(handle))
    }

    /// A member of Trusted Types, on `this`.
    pub(super) fn trusted_member(
        &self,
        cx: &mut HostContext<'_>,
        member: Member,
        this: HostObject,
        args: &[HostValue],
    ) -> Result<HostValue, Error> {
        match (member.class, member.name, member.access) {
            (TRUSTED_TYPE_POLICY_FACTORY, "createPolicy", Access::Call) => {
                self.create_policy(cx, args)
            }
            (TRUSTED_TYPE_POLICY_FACTORY, "isHTML" | "isScript" | "isScriptURL", Access::Call) => {
                let Some(value) = args.first() else {
                    return Err(arguments_needed(
                        member.name,
                        "TrustedTypePolicyFactory",
                        1,
                        0,
                    ));
                };
                let wanted = match member.name {
                    "isHTML" => TRUSTED_HTML,
                    "isScript" => TRUSTED_SCRIPT,
                    _ => TRUSTED_SCRIPT_URL,
                };
                Ok(HostValue::Boolean(
                    cx.host_object(value)
                        .is_some_and(|object| object.class == wanted),
                ))
            }
            (TRUSTED_TYPE_POLICY_FACTORY, "emptyHTML", Access::Get) => {
                self.empty_trusted(cx, TRUSTED_HTML)
            }
            (TRUSTED_TYPE_POLICY_FACTORY, "emptyScript", Access::Get) => {
                self.empty_trusted(cx, TRUSTED_SCRIPT)
            }
            (TRUSTED_TYPE_POLICY_FACTORY, "defaultPolicy", Access::Get) => {
                Ok(match self.trusted.borrow().default {
                    Some(id) => HostValue::Object(HostObject {
                        class: TRUSTED_TYPE_POLICY,
                        id,
                    }),
                    None => HostValue::Null,
                })
            }
            (TRUSTED_TYPE_POLICY, "name", Access::Get) => {
                let trusted = self.trusted.borrow();
                let policy = usize::try_from(this.id)
                    .ok()
                    .and_then(|id| trusted.policies.get(id))
                    .ok_or_else(|| unsupported("a policy the page forgot"))?;
                Ok(HostValue::String(Arc::clone(&policy.name)))
            }
            (TRUSTED_TYPE_POLICY, name, Access::Call) => {
                let class = match name {
                    "createHTML" => TRUSTED_HTML,
                    "createScript" => TRUSTED_SCRIPT,
                    _ => TRUSTED_SCRIPT_URL,
                };
                self.create_trusted(cx, this.id, class, args)
            }
            (TRUSTED_HTML | TRUSTED_SCRIPT | TRUSTED_SCRIPT_URL, _, Access::Call) => self
                .trusted
                .borrow()
                .values
                .get(&this.id)
                .map(|data| HostValue::String(Arc::clone(data)))
                .ok_or_else(|| unsupported("a trusted value the page forgot")),
            (_, name, _) => Err(unsupported(format!(
                "`{name}` of Trusted Types is not supported yet"
            ))),
        }
    }

    /// `createPolicy(policyName, policyOptions)`: the name, then the
    /// options' callbacks in their order; a second `default` policy is
    /// refused, as Chromium refuses it. Without a policy that restricts
    /// them, any name is allowed, and the same name again.
    fn create_policy(
        &self,
        cx: &mut HostContext<'_>,
        args: &[HostValue],
    ) -> Result<HostValue, Error> {
        if self.restrictions().names {
            return Err(unsupported(
                "`createPolicy` in a page whose Content-Security-Policy lists the names of its policies with `trusted-types` is not supported yet",
            ));
        }
        let Some(name) = args.first() else {
            return Err(arguments_needed(
                "createPolicy",
                "TrustedTypePolicyFactory",
                1,
                0,
            ));
        };
        if cx.is_symbol(name) {
            return Err(create_policy_error(
                "Cannot convert a Symbol value to a string",
            ));
        }
        let name = cx.to_string(name)?;
        let options = args.get(1).cloned().unwrap_or(HostValue::Undefined);
        let mut callbacks = [None, None, None];
        match &options {
            HostValue::Undefined | HostValue::Null => {}
            HostValue::Object(_) | HostValue::Script(_) if !cx.is_symbol(&options) => {
                for (slot, member) in
                    callbacks
                        .iter_mut()
                        .zip(["createHTML", "createScript", "createScriptURL"])
                {
                    match cx.get(&options, member)? {
                        HostValue::Undefined => {}
                        HostValue::Script(handle) if cx.is_function(handle) => {
                            *slot = Some(handle);
                        }
                        _ => {
                            return Err(create_policy_error(&format!(
                                "Failed to read the '{member}' property from 'TrustedTypePolicyOptions': The given value is not a function."
                            )));
                        }
                    }
                }
            }
            _ => {
                return Err(create_policy_error(
                    "The provided value is not of type 'TrustedTypePolicyOptions'.",
                ));
            }
        }
        let mut trusted = self.trusted.borrow_mut();
        let is_default = &*name == "default";
        if is_default && trusted.default.is_some() {
            return Err(create_policy_error(
                "Policy with name \"default\" already exists.",
            ));
        }
        for handle in callbacks.iter().flatten() {
            cx.keep(*handle);
        }
        let [html, script, url] = callbacks;
        let id = trusted.policies.len() as u64;
        trusted.policies.push(Policy {
            name,
            html,
            script,
            url,
        });
        if is_default {
            trusted.default = Some(id);
        }
        Ok(HostValue::Object(HostObject {
            class: TRUSTED_TYPE_POLICY,
            id,
        }))
    }

    /// `createHTML(input, ...arguments)` and its kin on policy `policy`:
    /// the callback of the options, called with the input as a string and
    /// the other arguments, `this` undefined; what it returns, as a
    /// string (`null` and `undefined` as the empty one), in a new value.
    fn create_trusted(
        &self,
        cx: &mut HostContext<'_>,
        policy: u64,
        class: u32,
        args: &[HostValue],
    ) -> Result<HostValue, Error> {
        let (method, callback_type) = kind_names(class);
        let Some(input) = args.first() else {
            return Err(arguments_needed(method, "TrustedTypePolicy", 1, 0));
        };
        if cx.is_symbol(input) {
            return Err(script_error(
                "TypeError",
                &format!(
                    "Failed to execute '{method}' on 'TrustedTypePolicy': Cannot convert a Symbol value to a string"
                ),
            ));
        }
        let input = cx.to_string(input)?;
        let (name, callback) = {
            let trusted = self.trusted.borrow();
            let found = usize::try_from(policy)
                .ok()
                .and_then(|id| trusted.policies.get(id))
                .ok_or_else(|| unsupported("a policy the page forgot"))?;
            let callback = match class {
                TRUSTED_HTML => found.html,
                TRUSTED_SCRIPT => found.script,
                _ => found.url,
            };
            (Arc::clone(&found.name), callback)
        };
        let Some(callback) = callback else {
            return Err(script_error(
                "TypeError",
                &format!(
                    "Failed to execute '{method}' on 'TrustedTypePolicy': Policy {name}'s TrustedTypePolicyOptions did not specify a '{method}' member."
                ),
            ));
        };
        let mut values = vec![HostValue::String(input)];
        values.extend(args.iter().skip(1).cloned());
        let result = cx.call(callback, HostValue::Undefined, values)?;
        let data = match &result {
            HostValue::Undefined | HostValue::Null => Arc::from(""),
            value if cx.is_symbol(value) => {
                return Err(script_error(
                    "TypeError",
                    &format!(
                        "Failed to execute 'invoke' on '{callback_type}': Failed to execute '{method}' on 'TrustedTypePolicy': Cannot convert a Symbol value to a string"
                    ),
                ));
            }
            value => match cx.to_string(value) {
                Ok(data) => data,
                // Chromium rewrites the message of what the conversion
                // threw; whether into the same object is not checked.
                Err(error) if error.kind() == ErrorKind::Uncaught => {
                    return Err(unsupported(format!(
                        "an exception converting what `{callback_type}` returned is not supported yet"
                    )));
                }
                Err(error) => return Err(error),
            },
        };
        Ok(HostValue::Script(self.new_trusted(cx, class, data)?))
    }
}
