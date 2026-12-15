// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The document as a host of a `nav-js` realm: its interfaces, their
//! members, and how each reads or changes the `nav-dom` tree.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use nav_css::SelectorList;
use nav_dom::{Document, HTML_NAMESPACE, NodeData, NodeId};
use nav_js::{
    Access, Error, ErrorKind, Handle, Host, HostClass, HostContext, HostObject, HostValue,
    Interface, Member, script_error, unsupported,
};

use crate::interfaces::{Chromium, HTML_PLAIN, HTML_TAGS, INTERFACES, SVG_TAGS};

mod blob;
mod message;
mod observer;
mod trusted;
mod ua_data;
mod url;

// The interfaces, numbered by their place in `Dom::classes`.
const EVENT_TARGET: u32 = 0;
const NODE: u32 = 1;
const DOCUMENT: u32 = 2;
const ELEMENT: u32 = 3;
const HTML_ELEMENT: u32 = 4;
const CHARACTER_DATA: u32 = 5;
const TEXT: u32 = 6;
const COMMENT: u32 = 7;
const DOCUMENT_TYPE: u32 = 8;
const EVENT: u32 = 9;
const MOUSE_EVENT: u32 = 10;
const WINDOW: u32 = 11;
const PERFORMANCE: u32 = 12;
const PERFORMANCE_TIMING: u32 = 13;
const SVG_ELEMENT: u32 = 14;
const MATHML_ELEMENT: u32 = 15;
const HTML_DOCUMENT: u32 = 16;
const UI_EVENT: u32 = 17;
const POINTER_EVENT: u32 = 18;
const WINDOW_PROPERTIES: u32 = 19;
const NAVIGATOR: u32 = 20;
const TRUSTED_TYPE_POLICY_FACTORY: u32 = 21;
const TRUSTED_TYPE_POLICY: u32 = 22;
const TRUSTED_HTML: u32 = 23;
const TRUSTED_SCRIPT: u32 = 24;
const TRUSTED_SCRIPT_URL: u32 = 25;
const CUSTOM_EVENT: u32 = 26;
const NAVIGATOR_UA_DATA: u32 = 27;
const INTERSECTION_OBSERVER: u32 = 28;
const BLOB: u32 = 30;
const MESSAGE_EVENT: u32 = 31;
/// The first of the interfaces of HTML and SVG elements made from
/// [`interfaces::INTERFACES`], in its order.
const FIRST_GENERATED: u32 = 32;

/// The interface of Chromium named `name`.
fn chromium(name: &str) -> Option<&'static Chromium> {
    INTERFACES.iter().find(|interface| interface.name == name)
}

/// The interfaces below `HTMLElement` and `SVGElement`, each a class of its
/// own, numbered from [`FIRST_GENERATED`].
fn generated() -> impl Iterator<Item = &'static Chromium> {
    INTERFACES.iter().filter(|interface| {
        (interface.name.starts_with("HTML") || interface.name.starts_with("SVG"))
            && !matches!(
                interface.name,
                "HTMLElement" | "SVGElement" | "HTMLDocument"
            )
    })
}

/// The class of the interface named `name`.
fn class_index(name: &str) -> Option<u32> {
    CLASS_INDEX.with(|index| index.get(name).copied())
}

thread_local! {
    /// The classes by name.
    static CLASS_INDEX: HashMap<&'static str, u32> = {
        let fixed = [
            "EventTarget", "Node", "Document", "Element", "HTMLElement", "CharacterData",
            "Text", "Comment", "DocumentType", "Event", "MouseEvent", "Window", "Performance",
            "PerformanceTiming", "SVGElement", "MathMLElement", "HTMLDocument", "UIEvent",
            "PointerEvent", "WindowProperties", "Navigator", "TrustedTypePolicyFactory",
            "TrustedTypePolicy", "TrustedHTML", "TrustedScript", "TrustedScriptURL",
            "CustomEvent", "NavigatorUAData", "IntersectionObserver", "IntersectionObserverEntry",
            "Blob", "MessageEvent",
        ];
        let mut index: HashMap<&'static str, u32> = fixed
            .iter()
            .zip(0..)
            .map(|(name, class)| (*name, class))
            .collect();
        for (interface, class) in generated().zip(FIRST_GENERATED..) {
            index.insert(interface.name, class);
        }
        index
    };
    /// The classes of HTML elements by name, and of SVG elements.
    static TAG_CLASSES: (HashMap<&'static str, u32>, HashMap<&'static str, u32>) = {
        let html = HTML_TAGS
            .iter()
            .filter_map(|(tag, interface)| Some((*tag, class_index(interface)?)))
            .chain(HTML_PLAIN.iter().map(|tag| (*tag, HTML_ELEMENT)))
            .collect();
        let svg = SVG_TAGS
            .iter()
            .filter_map(|(tag, interface)| Some((*tag, class_index(interface)?)))
            .collect();
        (html, svg)
    };
}

/// A class of the document, provided as far as `methods` and `accessors`
/// go: the other own members Chromium gives its prototype are refused, and
/// its constants, statics and interface object are Chromium's.
fn class(
    name: &'static str,
    parent: Option<u32>,
    methods: Vec<(&'static str, u32)>,
    accessors: Vec<(&'static str, bool)>,
) -> HostClass {
    let found = chromium(name);
    let provided = |member: &str| {
        methods.iter().any(|(name, _)| *name == member)
            || accessors.iter().any(|(name, _)| *name == member)
    };
    let unprovided = found
        .map(|interface| {
            interface
                .members
                .split(' ')
                .filter(|member| !member.is_empty() && !provided(member))
                .collect()
        })
        .unwrap_or_default();
    HostClass {
        name,
        parent,
        methods,
        accessors,
        unprovided,
        transient: false,
        interface: found.map_or(Interface::Illegal, |interface| interface.interface),
        constants: found
            .map(|interface| interface.constants.to_vec())
            .unwrap_or_default(),
        statics: found
            .map(|interface| interface.statics.split_whitespace().collect())
            .unwrap_or_default(),
        unforgeable: Vec::new(),
        promising: Vec::new(),
    }
}

/// Whether `name` is a valid custom element name, as Chromium 156 takes
/// it: an ASCII lowercase letter first, a hyphen, no ASCII uppercase, and
/// not one of the names SVG and MathML reserved.
fn custom_element_name(name: &str) -> bool {
    name.starts_with(|ch: char| ch.is_ascii_lowercase())
        && name.contains('-')
        && !name.chars().any(|ch| ch.is_ascii_uppercase())
        && !matches!(
            name,
            "annotation-xml"
                | "color-profile"
                | "font-face"
                | "font-face-src"
                | "font-face-uri"
                | "font-face-format"
                | "font-face-name"
                | "missing-glyph"
        )
}

/// The class of an HTML element named `name`.
fn html_class(name: &str) -> u32 {
    if let Some(class) = TAG_CLASSES.with(|(html, _)| html.get(name).copied()) {
        return class;
    }
    if custom_element_name(name) {
        HTML_ELEMENT
    } else {
        class_index("HTMLUnknownElement").unwrap_or(HTML_ELEMENT)
    }
}

/// The class of an SVG element named `name`.
fn svg_class(name: &str) -> u32 {
    TAG_CLASSES
        .with(|(_, svg)| svg.get(name).copied())
        .unwrap_or(SVG_ELEMENT)
}

const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";
const MATHML_NAMESPACE: &str = "http://www.w3.org/1998/Math/MathML";
const XMLNS_NAMESPACE: &str = "http://www.w3.org/2000/xmlns/";

/// The attributes of `PerformanceTiming`, in Chromium's order.
const TIMING_ATTRIBUTES: [&str; 21] = [
    "navigationStart",
    "unloadEventStart",
    "unloadEventEnd",
    "redirectStart",
    "redirectEnd",
    "fetchStart",
    "domainLookupStart",
    "domainLookupEnd",
    "connectStart",
    "connectEnd",
    "secureConnectionStart",
    "requestStart",
    "responseStart",
    "responseEnd",
    "domLoading",
    "domInteractive",
    "domContentLoadedEventStart",
    "domContentLoadedEventEnd",
    "domComplete",
    "loadEventStart",
    "loadEventEnd",
];

/// The interfaces `document.createEvent` gives for the names it takes, in
/// ASCII lowercase, as far as the engine has them: Chromium 156 takes more,
/// which are refused, and throws a `DOMException` for the rest.
fn event_interface(name: &str) -> Option<u32> {
    match name.to_ascii_lowercase().as_str() {
        "event" | "events" | "htmlevents" | "svgevents" => Some(EVENT),
        "mouseevent" | "mouseevents" => Some(MOUSE_EVENT),
        "customevent" => Some(CUSTOM_EVENT),
        _ => None,
    }
}

/// Members of the window Chromium has as its own properties, which the
/// engine does not provide yet.
const WINDOW_UNPROVIDED: &[&str] = &[
    "location",
    "history",
    "localStorage",
    "sessionStorage",
    "outerWidth",
    "outerHeight",
    "screen",
    "screenX",
    "screenY",
    "screenLeft",
    "screenTop",
    "matchMedia",
    "getComputedStyle",
    "requestAnimationFrame",
    "cancelAnimationFrame",
    "requestIdleCallback",
    "cancelIdleCallback",
    "scroll",
    "scrollTo",
    "scrollBy",
    "open",
    "close",
    "alert",
    "confirm",
    "prompt",
    "print",
    "fetch",
    "crypto",
    "indexedDB",
    "caches",
    "customElements",
    "visualViewport",
    "origin",
    "opener",
    "frameElement",
    "length",
    "closed",
    "name",
    "status",
    "getSelection",
    "atob",
    "btoa",
    "structuredClone",
    "reportError",
];

/// The members of the window that are its own properties, as Chromium 156
/// has them, and `[Replaceable]`: the viewport, the scroll position, the
/// screen. Those not in the class's accessors are refused.
const WINDOW_REPLACEABLE: &[&str] = &[
    "innerWidth",
    "innerHeight",
    "scrollX",
    "scrollY",
    "pageXOffset",
    "pageYOffset",
    "devicePixelRatio",
    "outerWidth",
    "outerHeight",
    "screenX",
    "screenY",
    "screenLeft",
    "screenTop",
    "screen",
    "visualViewport",
];

/// The attributes of `Navigator` the page provides, each with a value Nav
/// can stand behind (docs/compilation.md, M6ah); Chromium's others are
/// refused.
const NAVIGATOR_ACCESSORS: &[&str] = &[
    "vendorSub",
    "productSub",
    "doNotTrack",
    "cookieEnabled",
    "appCodeName",
    "appName",
    "appVersion",
    "platform",
    "product",
    "userAgent",
    "onLine",
    "webdriver",
    "pdfViewerEnabled",
    "userAgentData",
];

/// The navigator, one object for the page's life.
const THE_NAVIGATOR: HostObject = HostObject {
    class: NAVIGATOR,
    id: 0,
};

/// The window, the realm's global object.
const THE_WINDOW: HostObject = HostObject {
    class: WINDOW,
    id: 0,
};

/// What listeners listen on: a node, or the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Target {
    Node(NodeId),
    Window,
}

fn target_value(document: &Document, target: Option<Target>) -> HostValue {
    match target {
        Some(Target::Node(node)) => wrap(document, Some(node)),
        Some(Target::Window) => HostValue::Object(THE_WINDOW),
        None => HostValue::Null,
    }
}

/// `eventPhase` values.
const NONE: u8 = 0;
const CAPTURING: u8 = 1;
const AT_TARGET: u8 = 2;
const BUBBLING: u8 = 3;

/// A listener of an event target.
#[derive(Clone)]
struct Listener {
    kind: Arc<str>,
    callback: Handle,
    capture: bool,
    once: bool,
    passive: bool,
    /// Set when it is removed, so that a dispatch under way skips it.
    removed: Rc<Cell<bool>>,
    /// The listener of an event handler (`onclick`...), whose function is
    /// read when it runs; `addEventListener` and `removeEventListener`
    /// never see it.
    handler: bool,
}

/// The event handlers of `HTMLElement`, in Chromium's order.
const HTML_ELEMENT_HANDLERS: &[&str] = &[
    "onabort",
    "onbeforeinput",
    "onbeforematch",
    "onbeforetoggle",
    "onblur",
    "oncancel",
    "oncanplay",
    "oncanplaythrough",
    "onchange",
    "onclick",
    "onclose",
    "oncommand",
    "oncontentvisibilityautostatechange",
    "oncontextlost",
    "oncontextmenu",
    "oncontextrestored",
    "oncuechange",
    "ondblclick",
    "ondrag",
    "ondragend",
    "ondragenter",
    "ondragleave",
    "ondragover",
    "ondragstart",
    "ondrop",
    "ondurationchange",
    "onemptied",
    "onended",
    "onerror",
    "onfocus",
    "onformdata",
    "oninput",
    "oninvalid",
    "onkeydown",
    "onkeypress",
    "onkeyup",
    "onload",
    "onloadeddata",
    "onloadedmetadata",
    "onloadstart",
    "onmousedown",
    "onmouseenter",
    "onmouseleave",
    "onmousemove",
    "onmouseout",
    "onmouseover",
    "onmouseup",
    "onmousewheel",
    "onpause",
    "onplay",
    "onplaying",
    "onprogress",
    "onratechange",
    "onreset",
    "onresize",
    "onscroll",
    "onscrollend",
    "onsecuritypolicyviolation",
    "onseeked",
    "onseeking",
    "onselect",
    "onslotchange",
    "onstalled",
    "onsubmit",
    "onsuspend",
    "ontimeupdate",
    "ontoggle",
    "onvolumechange",
    "onwaiting",
    "onwebkitanimationend",
    "onwebkitanimationiteration",
    "onwebkitanimationstart",
    "onwebkittransitionend",
    "onwheel",
    "onauxclick",
    "ongotpointercapture",
    "onlostpointercapture",
    "onpointerdown",
    "onpointermove",
    "onpointerup",
    "onpointercancel",
    "onpointerover",
    "onpointerout",
    "onpointerenter",
    "onpointerleave",
    "onselectstart",
    "onselectionchange",
    "onanimationcancel",
    "onanimationend",
    "onanimationiteration",
    "onanimationstart",
    "ontransitionrun",
    "ontransitionstart",
    "ontransitionend",
    "ontransitioncancel",
    "onbeforexrselect",
    "oncopy",
    "oncut",
    "onpaste",
    "onscrollsnapchange",
    "onscrollsnapchanging",
    "onpointerrawupdate",
];

/// The event handlers of `Document`, in Chromium's order.
const DOCUMENT_HANDLERS: &[&str] = &[
    "onreadystatechange",
    "onpointerlockchange",
    "onpointerlockerror",
    "onbeforecopy",
    "onbeforecut",
    "onbeforepaste",
    "onfreeze",
    "onprerenderingchange",
    "onresume",
    "onsearch",
    "onvisibilitychange",
    "onfullscreenchange",
    "onfullscreenerror",
    "onwebkitfullscreenchange",
    "onwebkitfullscreenerror",
    "onabort",
    "onbeforeinput",
    "onbeforematch",
    "onbeforetoggle",
    "onblur",
    "oncancel",
    "oncanplay",
    "oncanplaythrough",
    "onchange",
    "onclick",
    "onclose",
    "oncommand",
    "oncontentvisibilityautostatechange",
    "oncontextlost",
    "oncontextmenu",
    "oncontextrestored",
    "oncuechange",
    "ondblclick",
    "ondrag",
    "ondragend",
    "ondragenter",
    "ondragleave",
    "ondragover",
    "ondragstart",
    "ondrop",
    "ondurationchange",
    "onemptied",
    "onended",
    "onerror",
    "onfocus",
    "onformdata",
    "oninput",
    "oninvalid",
    "onkeydown",
    "onkeypress",
    "onkeyup",
    "onload",
    "onloadeddata",
    "onloadedmetadata",
    "onloadstart",
    "onmousedown",
    "onmouseenter",
    "onmouseleave",
    "onmousemove",
    "onmouseout",
    "onmouseover",
    "onmouseup",
    "onmousewheel",
    "onpause",
    "onplay",
    "onplaying",
    "onprogress",
    "onratechange",
    "onreset",
    "onresize",
    "onscroll",
    "onscrollend",
    "onsecuritypolicyviolation",
    "onseeked",
    "onseeking",
    "onselect",
    "onslotchange",
    "onstalled",
    "onsubmit",
    "onsuspend",
    "ontimeupdate",
    "ontoggle",
    "onvolumechange",
    "onwaiting",
    "onwebkitanimationend",
    "onwebkitanimationiteration",
    "onwebkitanimationstart",
    "onwebkittransitionend",
    "onwheel",
    "onauxclick",
    "ongotpointercapture",
    "onlostpointercapture",
    "onpointerdown",
    "onpointermove",
    "onpointerup",
    "onpointercancel",
    "onpointerover",
    "onpointerout",
    "onpointerenter",
    "onpointerleave",
    "onselectstart",
    "onselectionchange",
    "onanimationcancel",
    "onanimationend",
    "onanimationiteration",
    "onanimationstart",
    "ontransitionrun",
    "ontransitionstart",
    "ontransitionend",
    "ontransitioncancel",
    "onbeforexrselect",
    "oncopy",
    "oncut",
    "onpaste",
    "onpointerrawupdate",
    "onscrollsnapchange",
    "onscrollsnapchanging",
];

/// The event handlers of the window, in Chromium's order.
const WINDOW_HANDLERS: &[&str] = &[
    "onpagereveal",
    "onsearch",
    "onappinstalled",
    "onbeforeinstallprompt",
    "onabort",
    "onbeforeinput",
    "onbeforematch",
    "onbeforetoggle",
    "onblur",
    "oncancel",
    "oncanplay",
    "oncanplaythrough",
    "onchange",
    "onclick",
    "onclose",
    "oncommand",
    "oncontentvisibilityautostatechange",
    "oncontextlost",
    "oncontextmenu",
    "oncontextrestored",
    "oncuechange",
    "ondblclick",
    "ondrag",
    "ondragend",
    "ondragenter",
    "ondragleave",
    "ondragover",
    "ondragstart",
    "ondrop",
    "ondurationchange",
    "onemptied",
    "onended",
    "onerror",
    "onfocus",
    "onformdata",
    "oninput",
    "oninvalid",
    "onkeydown",
    "onkeypress",
    "onkeyup",
    "onload",
    "onloadeddata",
    "onloadedmetadata",
    "onloadstart",
    "onmousedown",
    "onmouseenter",
    "onmouseleave",
    "onmousemove",
    "onmouseout",
    "onmouseover",
    "onmouseup",
    "onmousewheel",
    "onpause",
    "onplay",
    "onplaying",
    "onprogress",
    "onratechange",
    "onreset",
    "onresize",
    "onscroll",
    "onscrollend",
    "onsecuritypolicyviolation",
    "onseeked",
    "onseeking",
    "onselect",
    "onslotchange",
    "onstalled",
    "onsubmit",
    "onsuspend",
    "ontimeupdate",
    "ontoggle",
    "onvolumechange",
    "onwaiting",
    "onwebkitanimationend",
    "onwebkitanimationiteration",
    "onwebkitanimationstart",
    "onwebkittransitionend",
    "onwheel",
    "onauxclick",
    "ongotpointercapture",
    "onlostpointercapture",
    "onpointerdown",
    "onpointermove",
    "onpointerup",
    "onpointercancel",
    "onpointerover",
    "onpointerout",
    "onpointerenter",
    "onpointerleave",
    "onselectstart",
    "onselectionchange",
    "onanimationcancel",
    "onanimationend",
    "onanimationiteration",
    "onanimationstart",
    "ontransitionrun",
    "ontransitionstart",
    "ontransitionend",
    "ontransitioncancel",
    "onbeforexrselect",
    "onafterprint",
    "onbeforeprint",
    "onbeforeunload",
    "onhashchange",
    "onlanguagechange",
    "onmessage",
    "onmessageerror",
    "onoffline",
    "ononline",
    "onpagehide",
    "onpageshow",
    "onpopstate",
    "onrejectionhandled",
    "onstorage",
    "onunhandledrejection",
    "onunload",
    "ondevicemotion",
    "ondeviceorientation",
    "ondeviceorientationabsolute",
    "onpointerrawupdate",
    "onpageswap",
    "onscrollsnapchange",
    "onscrollsnapchanging",
    "ongamepadconnected",
    "ongamepaddisconnected",
];

/// The event handlers of `Element`, in Chromium's order.
const ELEMENT_HANDLERS: &[&str] = &[
    "onbeforecopy",
    "onbeforecut",
    "onbeforepaste",
    "onsearch",
    "onfullscreenchange",
    "onfullscreenerror",
    "onwebkitfullscreenchange",
    "onwebkitfullscreenerror",
];

/// An event, while it lives.
struct EventState {
    kind: Arc<str>,
    bubbles: bool,
    cancelable: bool,
    composed: bool,
    trusted: bool,
    target: Option<Target>,
    current: Option<Target>,
    phase: u8,
    canceled: bool,
    stop: bool,
    stop_immediate: bool,
    in_passive: bool,
    /// Whether it has a type: `document.createEvent` makes one without,
    /// until `initEvent`.
    initialized: bool,
    /// Whether it is being dispatched.
    dispatching: bool,
    /// When it was made, on the realm's clock, as `performance.now()`
    /// reads it.
    time_stamp: f64,
}

thread_local! {
    /// The document of the realm of this thread.
    static DOM: RefCell<Option<Rc<Dom>>> = const { RefCell::new(None) };
}

/// The document, which the realm reaches through [`Host`].
pub(crate) struct Dom {
    document: RefCell<Document>,
    listeners: RefCell<HashMap<Target, Vec<Listener>>>,
    events: RefCell<HashMap<u64, EventState>>,
    next_event: Cell<u64>,
    /// Elements whose `click()` is dispatching.
    clicking: RefCell<HashSet<NodeId>>,
    /// The moments of the page's life `performance.timing` reports.
    milestones: RefCell<Milestones>,
    /// The viewport the embedder gave, if it gave one.
    viewport: Cell<Option<crate::Viewport>>,
    /// Whether the embedder fired the event being dispatched, as a user's
    /// click or the end of parsing: no script runs below its listeners.
    embedder: Cell<bool>,
    /// How many dispatches are under way, one inside another.
    depth: Cell<u32>,
    /// The visibility the embedder gave, if it gave one.
    visibility: Cell<Option<crate::Visibility>>,
    /// What the embedder said of the browser, if it said it.
    navigator: RefCell<Option<crate::Navigator>>,
    /// The policies of `trustedTypes` and the values they made.
    trusted: RefCell<trusted::Trusted>,
    /// The document's URL, if the embedder gave it.
    url: RefCell<Option<String>>,
    /// The intersection observers the scripts hold, by number.
    observers: RefCell<HashMap<u64, observer::Observer>>,
    next_observer: Cell<u64>,
    /// The blobs the scripts hold, by number.
    blobs: RefCell<HashMap<u64, blob::BlobData>>,
    next_blob: Cell<u64>,
}

/// The moments of the page's life that `performance.timing` reports, on
/// the realm's clock; `None` until they come. The document is parsed
/// before the scripts run, as their realm starts, so parsing ends when
/// the embedder fires `DOMContentLoaded`, and the page is complete when it
/// fires `load`.
#[derive(Default)]
struct Milestones {
    dom_interactive: Option<f64>,
    content_loaded_start: Option<f64>,
    content_loaded_end: Option<f64>,
    dom_complete: Option<f64>,
    load_start: Option<f64>,
    load_end: Option<f64>,
}

/// An event of the page's life whose end `performance.timing` reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LifeEvent {
    ContentLoaded,
    Load,
}

impl LifeEvent {
    /// The event the embedder fires at the document, or at the window, as
    /// `kind`, if it is one of the page's life.
    pub(crate) fn of(kind: &str, at_window: bool) -> Option<LifeEvent> {
        match (kind, at_window) {
            ("DOMContentLoaded", false) => Some(LifeEvent::ContentLoaded),
            ("load", true) => Some(LifeEvent::Load),
            _ => None,
        }
    }
}

impl Milestones {
    /// Notes the start of `event`, the first time it comes, at `now`:
    /// `DOMContentLoaded` ends parsing, `load` completes the document (and
    /// ends parsing first if nothing fired `DOMContentLoaded`).
    fn start(&mut self, event: LifeEvent, now: f64) {
        let start_content_loaded = |this: &mut Milestones| {
            if this.dom_interactive.is_none() {
                this.dom_interactive = Some(now);
                this.content_loaded_start = Some(now);
            }
        };
        match event {
            LifeEvent::ContentLoaded => start_content_loaded(self),
            LifeEvent::Load => {
                if self.dom_complete.is_none() {
                    start_content_loaded(self);
                    self.content_loaded_end.get_or_insert(now);
                    self.dom_complete = Some(now);
                    self.load_start = Some(now);
                }
            }
        }
    }

    /// Notes the end of `event`, once its listeners and their microtasks
    /// ran.
    fn end(&mut self, event: LifeEvent, now: f64) {
        match event {
            LifeEvent::ContentLoaded if self.content_loaded_start.is_some() => {
                self.content_loaded_end.get_or_insert(now);
            }
            LifeEvent::Load if self.load_start.is_some() => {
                self.load_end.get_or_insert(now);
            }
            _ => {}
        }
    }
}

/// A copy of the document, on the realm's thread.
/// Whether the window has listeners that would hear an exception or a
/// rejection nobody handled: `error` and `unhandledrejection`.
pub(crate) fn listens_for_errors() -> bool {
    DOM.with(|dom| {
        dom.borrow().as_ref().is_some_and(|dom| {
            dom.listens(Target::Window, "error")
                || dom.listens(Target::Window, "unhandledrejection")
        })
    })
}

pub(crate) fn snapshot() -> Option<Document> {
    DOM.with(|dom| {
        dom.borrow()
            .as_ref()
            .map(|dom| dom.document.borrow().clone())
    })
}

/// Clicks node `index`, as a user would. Returns whether it is an element.
pub(crate) fn click_index(cx: &mut HostContext<'_>, index: usize) -> Result<bool, Error> {
    let dom = DOM.with(|dom| dom.borrow().clone());
    let (Some(dom), Some(node)) = (dom, NodeId::from_arena_index(index)) else {
        return Ok(false);
    };
    if !is_element(&dom.document.borrow(), node) {
        return Ok(false);
    }
    dom.as_embedder(|| dom.click(cx, node, true))?;
    Ok(true)
}

/// Fires a trusted event `kind` at the document, such as
/// `DOMContentLoaded`.
pub(crate) fn fire_at_document(
    cx: &mut HostContext<'_>,
    kind: &str,
    bubbles: bool,
    cancelable: bool,
) -> Result<(), Error> {
    let dom = DOM.with(|dom| dom.borrow().clone());
    let Some(dom) = dom else {
        return Ok(());
    };
    if let Some(event) = LifeEvent::of(kind, false) {
        dom.milestones.borrow_mut().start(event, cx.now());
    }
    let root = dom.document.borrow().root();
    let (event, handle) = dom.new_event_with(cx, EVENT, kind, true, bubbles, cancelable)?;
    dom.as_embedder(|| dom.dispatch(cx, Target::Node(root), event, handle))?;
    Ok(())
}

/// Fires a trusted event `kind` at the window, such as `load`.
pub(crate) fn fire_at_window(cx: &mut HostContext<'_>, kind: &str) -> Result<(), Error> {
    let dom = DOM.with(|dom| dom.borrow().clone());
    let Some(dom) = dom else {
        return Ok(());
    };
    if let Some(event) = LifeEvent::of(kind, true) {
        dom.milestones.borrow_mut().start(event, cx.now());
    }
    let (event, handle) = dom.new_event_with(cx, EVENT, kind, true, false, false)?;
    dom.as_embedder(|| dom.dispatch(cx, Target::Window, event, handle))?;
    Ok(())
}

/// Gives the page its viewport. When its size changes, `resize` fires at
/// the window; returns whether the window listens for it, so that the
/// embedder knows the document may have changed.
pub(crate) fn set_viewport(
    cx: &mut HostContext<'_>,
    viewport: crate::Viewport,
) -> Result<bool, Error> {
    let Some(dom) = DOM.with(|dom| dom.borrow().clone()) else {
        return Ok(false);
    };
    let previous = dom.viewport.replace(Some(viewport));
    let resized = previous.is_some_and(|previous| {
        previous.width != viewport.width || previous.height != viewport.height
    });
    if !resized {
        return Ok(false);
    }
    let listened = dom.listens(Target::Window, "resize");
    fire_at_window(cx, "resize")?;
    Ok(listened)
}

/// Gives the page its visibility, once: Nav fires no `visibilitychange`,
/// so a later change is refused rather than made silently.
pub(crate) fn set_visibility(visibility: crate::Visibility) -> Result<(), Error> {
    let Some(dom) = DOM.with(|dom| dom.borrow().clone()) else {
        return Ok(());
    };
    match dom.visibility.get() {
        Some(previous) if previous != visibility => Err(unsupported(
            "a change of the visibility of a page is not supported yet: `visibilitychange` is not fired",
        )),
        _ => {
            dom.visibility.set(Some(visibility));
            Ok(())
        }
    }
}

/// Tells the page what the browser is, for `navigator`.
pub(crate) fn set_navigator(navigator: crate::Navigator) {
    if let Some(dom) = DOM.with(|dom| dom.borrow().clone()) {
        *dom.navigator.borrow_mut() = Some(navigator);
    }
}

/// Tells the page what the response its document came in said: its URL,
/// and its policies. In a page that is not a secure context, the members
/// Chromium has only in secure contexts go, as if never there.
pub(crate) fn set_response(
    cx: &mut HostContext<'_>,
    response: &crate::Response,
) -> Result<(), Error> {
    let Some(dom) = DOM.with(|dom| dom.borrow().clone()) else {
        return Ok(());
    };
    for policy in &response.security_policies {
        dom.restrict(trusted::Restrictions::of(policy));
    }
    *dom.url.borrow_mut() = response.url.clone();
    if dom.secure_context() == Some(false) {
        let navigator = cx.get(&HostValue::Object(THE_WINDOW), "Navigator")?;
        let prototype = cx.get(&navigator, "prototype")?;
        cx.delete(&prototype, "userAgentData")?;
    }
    Ok(())
}

/// Notes the end of `event`, after its listeners and their microtasks.
pub(crate) fn end_life_event(cx: &HostContext<'_>, event: LifeEvent) {
    if let Some(dom) = DOM.with(|dom| dom.borrow().clone()) {
        dom.milestones.borrow_mut().end(event, cx.now());
    }
}

/// Clicks the first element `selectors` matches, as a user would: a
/// trusted `click` event. Returns whether one matched.
pub(crate) fn click(cx: &mut HostContext<'_>, selectors: &str) -> Result<bool, Error> {
    let dom = DOM.with(|dom| dom.borrow().clone());
    let Some(dom) = dom else {
        return Ok(false);
    };
    let list = SelectorList::parse(selectors)
        .map_err(|_| unsupported(format!("the selector `{selectors}` is not supported yet")))?;
    let found = {
        let document = dom.document.borrow();
        descendants(&document, document.root())
            .into_iter()
            .find(|node| is_element(&document, *node) && list.matches(&document, *node))
    };
    match found {
        Some(node) => {
            dom.as_embedder(|| dom.click(cx, node, true))?;
            Ok(true)
        }
        None => Ok(false),
    }
}

fn truthy(value: &HostValue) -> bool {
    match value {
        HostValue::Undefined | HostValue::Null => false,
        HostValue::Boolean(value) => *value,
        HostValue::Number(value) => *value != 0.0 && !value.is_nan(),
        HostValue::String(value) => !value.is_empty(),
        HostValue::Object(_) | HostValue::Script(_) => true,
    }
}

/// A `DOMString` argument of a constructor: `ToString`, but a symbol
/// throws with the constructor's name, as V8's bindings say.
fn dom_string(
    cx: &mut HostContext<'_>,
    value: &HostValue,
    interface: &str,
) -> Result<Arc<str>, Error> {
    if cx.is_symbol(value) {
        return Err(script_error(
            "TypeError",
            &format!(
                "Failed to construct '{interface}': Cannot convert a Symbol value to a string"
            ),
        ));
    }
    cx.to_string(value)
}

/// An `unsigned long` argument of `new Image` as the attribute it sets: Web
/// IDL's conversion, modulo 2^32, then HTML's rule for reflected unsigned
/// longs, which writes 0 for a value above 2^31 - 1.
fn image_dimension(cx: &mut HostContext<'_>, value: &HostValue) -> Result<String, Error> {
    if cx.is_symbol(value) {
        return Err(script_error(
            "TypeError",
            "Failed to construct 'Image': Cannot convert a Symbol value to a number",
        ));
    }
    let number = cx.to_number(value)?;
    let value = if number.is_finite() {
        number.trunc().rem_euclid(4_294_967_296.0)
    } else {
        0.0
    };
    // Whole, from 0 to 2^31 - 1 (`-0` is 0): exact as an integer.
    Ok(if value > 2_147_483_647.0 {
        "0".to_owned()
    } else {
        (value as u32).to_string()
    })
}

impl Dom {
    /// `new Image(width, height)`: an `img` of the document, detached,
    /// whose `width` and `height` attributes are the arguments given,
    /// converted in order; a trailing `undefined` is no argument, as Web
    /// IDL's overload resolution drops it, extra arguments counted.
    fn construct_image(
        &self,
        cx: &mut HostContext<'_>,
        args: &[HostValue],
    ) -> Result<HostValue, Error> {
        // Trailing `undefined`s go first, extra arguments included:
        // `new Image(undefined, undefined, 3)` gives both attributes.
        let mut given = args.len();
        while given > 0 && matches!(args[given - 1], HostValue::Undefined) {
            given -= 1;
        }
        let given = given.min(2);
        let mut attributes = Vec::new();
        for (index, name) in ["width", "height"].into_iter().enumerate().take(given) {
            let value = image_dimension(cx, &args[index])?;
            attributes.push(nav_dom::Attribute::new(name, value));
        }
        let mut document = self.document.borrow_mut();
        let image = document.create_element("img", attributes);
        Ok(wrap(&document, Some(image)))
    }

    /// Whether `kind` is an event of images `target` would fire: Nav never
    /// fetches an image for a script, nor fires `load` or `error` at an
    /// `img`, where Chromium does, so listening for them is refused.
    fn refuse_image_listener(&self, target: Target, kind: &str) -> Result<(), Error> {
        let Target::Node(node) = target else {
            return Ok(());
        };
        let is_image = matches!(
            self.document.borrow().node(node).map(nav_dom::Node::data),
            Some(NodeData::Element(element))
                if element.namespace() == HTML_NAMESPACE && element.name() == "img"
        );
        if is_image && matches!(kind, "load" | "error") {
            return Err(unsupported(format!(
                "listening for `{kind}` on an image is not supported yet: the engine does not fire it"
            )));
        }
        Ok(())
    }

    /// `new Event(type, eventInitDict)`, or `new CustomEvent(...)` for
    /// `class` [`CUSTOM_EVENT`]: an event as `createEvent` and `initEvent`
    /// make one, not trusted, with the members of the dictionary read in
    /// their order, `bubbles`, `cancelable`, `composed`, then `detail`
    /// (`null` when missing or `undefined`), after the type is converted.
    fn construct_event(
        &self,
        cx: &mut HostContext<'_>,
        args: &[HostValue],
        class: u32,
    ) -> Result<HostValue, Error> {
        let (interface, dictionary) = if class == CUSTOM_EVENT {
            ("CustomEvent", "CustomEventInit")
        } else {
            ("Event", "EventInit")
        };
        let Some(kind) = args.first() else {
            return Err(script_error(
                "TypeError",
                &format!(
                    "Failed to construct '{interface}': 1 argument required, but only 0 present."
                ),
            ));
        };
        let kind = dom_string(cx, kind, interface)?;
        let init = args.get(1).cloned().unwrap_or(HostValue::Undefined);
        let (bubbles, cancelable, composed, detail) = match &init {
            HostValue::Undefined | HostValue::Null => (false, false, false, HostValue::Null),
            HostValue::Object(_) | HostValue::Script(_) if !cx.is_symbol(&init) => {
                let bubbles = truthy(&cx.get(&init, "bubbles")?);
                let cancelable = truthy(&cx.get(&init, "cancelable")?);
                let composed = truthy(&cx.get(&init, "composed")?);
                let detail = if class == CUSTOM_EVENT {
                    match cx.get(&init, "detail")? {
                        HostValue::Undefined => HostValue::Null,
                        detail => detail,
                    }
                } else {
                    HostValue::Null
                };
                (bubbles, cancelable, composed, detail)
            }
            _ => {
                return Err(script_error(
                    "TypeError",
                    &format!(
                        "Failed to construct '{interface}': The provided value is not of type '{dictionary}'."
                    ),
                ));
            }
        };
        let (id, handle) = self.make_event(cx, class, &kind, false, bubbles, cancelable, true)?;
        if let Some(state) = self.events.borrow_mut().get_mut(&id) {
            state.composed = composed;
        }
        if class == CUSTOM_EVENT {
            cx.hold(&HostValue::Script(handle), detail)?;
        }
        Ok(HostValue::Script(handle))
    }

    /// `detail` and `initCustomEvent(type, bubbles, cancelable, detail)` of
    /// a `CustomEvent`, whose `detail` its wrapper holds. `initCustomEvent`
    /// is `initEvent` that also sets `detail` (`null` when missing or
    /// `undefined`), and does nothing during a dispatch.
    fn custom_event_member(
        &self,
        cx: &mut HostContext<'_>,
        member: Member,
        event: u64,
        args: &[HostValue],
    ) -> Result<HostValue, Error> {
        let wrapper = cx
            .receiver()?
            .ok_or_else(|| unsupported("a `CustomEvent` without its wrapper"))?;
        match member.name {
            "detail" => cx.held(&wrapper),
            _ => {
                let Some(kind) = args.first() else {
                    return Err(arguments_needed("initCustomEvent", "CustomEvent", 1, 0));
                };
                let kind = cx.to_string(kind)?;
                let detail = match args.get(3) {
                    None | Some(HostValue::Undefined) => HostValue::Null,
                    Some(detail) => detail.clone(),
                };
                let dispatching = {
                    let mut events = self.events.borrow_mut();
                    let Some(state) = events.get_mut(&event) else {
                        return Err(unsupported("an event the page forgot"));
                    };
                    if !state.dispatching {
                        state.initialized = true;
                        state.stop = false;
                        state.stop_immediate = false;
                        state.canceled = false;
                        state.trusted = false;
                        state.kind = kind;
                        state.bubbles = args.get(1).is_some_and(truthy);
                        state.cancelable = args.get(2).is_some_and(truthy);
                    }
                    state.dispatching
                };
                if !dispatching {
                    cx.hold(&wrapper, detail)?;
                }
                Ok(HostValue::Undefined)
            }
        }
    }

    /// Reads the `capture` flag, and for `addEventListener` the `once` and
    /// `passive` flags, of a listener's options: a boolean, or an object.
    fn listener_options(
        cx: &mut HostContext<'_>,
        options: &HostValue,
        all: bool,
    ) -> Result<(bool, bool, bool), Error> {
        match options {
            HostValue::Script(_) | HostValue::Object(_) => {
                let capture = truthy(&cx.get(options, "capture")?);
                if !all {
                    return Ok((capture, false, false));
                }
                let once = truthy(&cx.get(options, "once")?);
                let passive = truthy(&cx.get(options, "passive")?);
                if !matches!(cx.get(options, "signal")?, HostValue::Undefined) {
                    return Err(unsupported(
                        "the `signal` option of `addEventListener` is not supported yet",
                    ));
                }
                Ok((capture, once, passive))
            }
            other => Ok((truthy(other), false, false)),
        }
    }

    /// Makes an event and its wrapper, valid during the current call: one
    /// that bubbles and may be canceled, as clicks do, unless `plain`.
    fn new_event(
        &self,
        cx: &mut HostContext<'_>,
        class: u32,
        kind: &str,
        trusted: bool,
    ) -> Result<(u64, Handle), Error> {
        self.new_event_with(cx, class, kind, trusted, true, true)
    }

    fn new_event_with(
        &self,
        cx: &mut HostContext<'_>,
        class: u32,
        kind: &str,
        trusted: bool,
        bubbles: bool,
        cancelable: bool,
    ) -> Result<(u64, Handle), Error> {
        self.make_event(cx, class, kind, trusted, bubbles, cancelable, true)
    }

    /// Makes an event of `class`; an uninitialized one is what
    /// `document.createEvent` gives, which is not composed.
    #[allow(clippy::too_many_arguments)]
    fn make_event(
        &self,
        cx: &mut HostContext<'_>,
        class: u32,
        kind: &str,
        trusted: bool,
        bubbles: bool,
        cancelable: bool,
        initialized: bool,
    ) -> Result<(u64, Handle), Error> {
        let id = self.next_event.get();
        self.next_event.set(id + 1);
        self.events.borrow_mut().insert(
            id,
            EventState {
                kind: Arc::from(kind),
                bubbles,
                cancelable,
                composed: matches!(class, MOUSE_EVENT | POINTER_EVENT) && initialized,
                trusted,
                target: None,
                current: None,
                phase: NONE,
                canceled: false,
                stop: false,
                stop_immediate: false,
                in_passive: false,
                initialized,
                dispatching: false,
                time_stamp: cx.now(),
            },
        );
        let handle = cx.wrap(HostObject { class, id })?;
        if class == CUSTOM_EVENT {
            cx.hold(&HostValue::Script(handle), HostValue::Null)?;
        }
        Ok((id, handle))
    }

    /// `click()`: a `click` event at `node`, unless one is under way there.
    fn click(&self, cx: &mut HostContext<'_>, node: NodeId, trusted: bool) -> Result<(), Error> {
        if !self.clicking.borrow_mut().insert(node) {
            return Ok(());
        }
        let result = self
            .new_event(cx, POINTER_EVENT, "click", trusted)
            .and_then(|(event, handle)| {
                self.dispatch(cx, Target::Node(node), event, handle)
                    .map(|_| ())
            });
        self.clicking.borrow_mut().remove(&node);
        result
    }

    /// The dispatch algorithm of the DOM standard, without shadow trees:
    /// the path from `target` up is fixed first; capturing listeners run
    /// from the top down, then those at the target, then, if the event
    /// bubbles, the others back up. Returns whether the event was not
    /// canceled.
    fn dispatch(
        &self,
        cx: &mut HostContext<'_>,
        target: Target,
        event: u64,
        handle: Handle,
    ) -> Result<bool, Error> {
        self.depth.set(self.depth.get() + 1);
        let result = self.dispatch_along(cx, target, event, handle);
        self.depth.set(self.depth.get() - 1);
        result
    }

    /// A microtask checkpoint after a listener that gave `result`. Whether
    /// Chromium reports what the listener threw before or after its
    /// microtasks run, and what it does with an exception or an unhandled
    /// rejection of one of them, is not checked: those are refused.
    fn checkpoint(
        &self,
        cx: &mut HostContext<'_>,
        result: &Result<HostValue, Error>,
    ) -> Result<(), Error> {
        if !cx.has_microtasks() {
            return Ok(());
        }
        if matches!(result, Err(error) if error.kind() == ErrorKind::Uncaught) {
            return Err(unsupported(
                "an exception from a listener of an event the browser fires, with microtasks queued, is not supported yet",
            ));
        }
        match cx.run_microtasks() {
            Err(error) if error.kind() == ErrorKind::Uncaught => Err(unsupported(
                "an exception or an unhandled rejection in the microtasks between the listeners of an event the browser fires is not supported yet",
            )),
            other => other,
        }
    }

    /// Runs `fire`, a dispatch the embedder starts, with no script below.
    fn as_embedder<T>(&self, fire: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        let previous = self.embedder.replace(true);
        let result = fire();
        self.embedder.set(previous);
        result
    }

    fn dispatch_along(
        &self,
        cx: &mut HostContext<'_>,
        target: Target,
        event: u64,
        handle: Handle,
    ) -> Result<bool, Error> {
        let path = {
            let document = self.document.borrow();
            let mut path = vec![target];
            if let Target::Node(node) = target {
                let mut current = node;
                while let Some(next) = parent(&document, current) {
                    path.push(Target::Node(next));
                    current = next;
                }
                // The document's parent is the window, except for `load`.
                let load = self
                    .events
                    .borrow()
                    .get(&event)
                    .is_some_and(|state| &*state.kind == "load");
                if current == document.root() && !load {
                    path.push(Target::Window);
                }
            }
            path
        };
        let bubbles = {
            let mut events = self.events.borrow_mut();
            let Some(state) = events.get_mut(&event) else {
                return Ok(true);
            };
            state.target = Some(target);
            state.dispatching = true;
            state.bubbles
        };
        if target == Target::Window {
            // At the window, its target, Chromium runs the listeners in
            // the order they came, capturing or not, in one pass.
            self.invoke_listeners(cx, target, event, handle, AT_TARGET, None)?;
        } else {
            for &node in path.iter().rev() {
                let phase = if node == target { AT_TARGET } else { CAPTURING };
                self.invoke_listeners(cx, node, event, handle, phase, Some(true))?;
            }
            for &node in &path {
                if node == target {
                    self.invoke_listeners(cx, node, event, handle, AT_TARGET, Some(false))?;
                } else if bubbles {
                    self.invoke_listeners(cx, node, event, handle, BUBBLING, Some(false))?;
                }
            }
        }
        let mut events = self.events.borrow_mut();
        let Some(state) = events.get_mut(&event) else {
            return Ok(true);
        };
        state.phase = NONE;
        state.current = None;
        state.stop = false;
        state.stop_immediate = false;
        state.dispatching = false;
        Ok(!state.canceled)
    }

    /// `dispatchEvent(event)` at `target`: an event the script made, or
    /// one dispatched before, which is no longer trusted. Returns whether
    /// it was not canceled.
    fn dispatch_member(
        &self,
        cx: &mut HostContext<'_>,
        target: Target,
        args: &[HostValue],
    ) -> Result<HostValue, Error> {
        let Some(value) = args.first() else {
            return Err(arguments_needed("dispatchEvent", "EventTarget", 1, 0));
        };
        let event = match cx.host_object(value) {
            Some(object) if is_event_class(object.class) => object,
            _ => {
                return Err(script_error(
                    "TypeError",
                    "Failed to execute 'dispatchEvent' on 'EventTarget': parameter 1 is not of type 'Event'.",
                ));
            }
        };
        let handle = match value {
            HostValue::Script(handle) => *handle,
            _ => return Err(unsupported("an event without its wrapper")),
        };
        {
            let mut events = self.events.borrow_mut();
            let Some(state) = events.get_mut(&event.id) else {
                return Err(unsupported("an event the page forgot"));
            };
            if !state.initialized || state.dispatching {
                return Err(unsupported(
                    "`dispatchEvent` of an event that is uninitialized or being dispatched throws a DOMException, which is not supported yet",
                ));
            }
            state.trusted = false;
        }
        let not_canceled = self.dispatch(cx, target, event.id, handle)?;
        Ok(HostValue::Boolean(not_canceled))
    }

    /// Runs the listeners of `node` for one pass of a dispatch: those of
    /// the `capture` kind, or all when `None`, in the order they were
    /// added, as they were when the pass began.
    fn invoke_listeners(
        &self,
        cx: &mut HostContext<'_>,
        node: Target,
        event: u64,
        handle: Handle,
        phase: u8,
        capture: Option<bool>,
    ) -> Result<(), Error> {
        let kind = {
            let mut events = self.events.borrow_mut();
            let Some(state) = events.get_mut(&event) else {
                return Ok(());
            };
            if state.stop {
                return Ok(());
            }
            state.phase = phase;
            state.current = Some(node);
            Arc::clone(&state.kind)
        };
        self.refuse_inline_handler(node, &kind)?;
        let listeners = self
            .listeners
            .borrow()
            .get(&node)
            .cloned()
            .unwrap_or_default();
        let this = {
            let document = self.document.borrow();
            target_value(&document, Some(node))
        };
        for listener in listeners {
            if listener.removed.get()
                || capture.is_some_and(|capture| listener.capture != capture)
                || listener.kind != kind
            {
                continue;
            }
            if listener.once {
                self.remove_listener(node, &listener);
            }
            if listener.passive
                && let Some(state) = self.events.borrow_mut().get_mut(&event)
            {
                state.in_passive = true;
            }
            // An event handler runs the function it holds now.
            let callback = if listener.handler {
                match self.handler_of(node, &kind) {
                    Some(callback) => callback,
                    None => continue,
                }
            } else {
                listener.callback
            };
            let result = cx.call(callback, this.clone(), vec![HostValue::Script(handle)]);
            // Once a listener of an event the embedder fired returns, no
            // script runs: the microtasks it queued run, before the next.
            if self.embedder.get() && self.depth.get() == 1 {
                self.checkpoint(cx, &result)?;
            }
            if let Some(state) = self.events.borrow_mut().get_mut(&event) {
                state.in_passive = false;
            }
            if listener.once {
                cx.release(listener.callback);
            }
            match result {
                // An event handler that returns `false` cancels the event.
                Ok(HostValue::Boolean(false)) if listener.handler => {
                    if let Some(state) = self.events.borrow_mut().get_mut(&event)
                        && state.cancelable
                        && !state.in_passive
                    {
                        state.canceled = true;
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    self.refuse_error_listeners(&error)?;
                    cx.report(error)?;
                }
            }
            let stop = self
                .events
                .borrow()
                .get(&event)
                .is_some_and(|state| state.stop_immediate);
            if stop {
                break;
            }
        }
        Ok(())
    }

    /// `addEventListener` or `removeEventListener` on `target`.
    fn listener_member(
        &self,
        cx: &mut HostContext<'_>,
        member: Member,
        target: Target,
        args: &[HostValue],
    ) -> Result<HostValue, Error> {
        let arg = |index: usize| args.get(index).cloned().unwrap_or(HostValue::Undefined);
        if args.len() < 2 {
            return Err(arguments_needed(member.name, "EventTarget", 2, args.len()));
        }
        let kind = cx.to_string(&arg(0))?;
        let callback = match arg(1) {
            HostValue::Undefined | HostValue::Null => return Ok(HostValue::Undefined),
            HostValue::Script(handle) if cx.is_function(handle) => handle,
            HostValue::Script(_) | HostValue::Object(_) => {
                return Err(unsupported(
                    "a listener that is an object with `handleEvent` is not supported yet",
                ));
            }
            _ => {
                return Err(script_error(
                    "TypeError",
                    &format!(
                        "Failed to execute '{}' on 'EventTarget': parameter 2 is not of type 'Object'.",
                        member.name
                    ),
                ));
            }
        };
        let adding = member.name == "addEventListener";
        if adding {
            self.refuse_image_listener(target, &kind)?;
        }
        let (capture, once, passive) = Self::listener_options(cx, &arg(2), adding)?;
        let existing = self.listeners.borrow().get(&target).and_then(|list| {
            list.iter()
                .find(|listener| {
                    !listener.handler
                        && *listener.kind == *kind
                        && listener.capture == capture
                        && cx.same(listener.callback, callback)
                })
                .cloned()
        });
        match (adding, existing) {
            (true, None) => {
                cx.keep(callback);
                self.listeners
                    .borrow_mut()
                    .entry(target)
                    .or_default()
                    .push(Listener {
                        kind,
                        callback,
                        capture,
                        once,
                        passive,
                        removed: Rc::new(Cell::new(false)),
                        handler: false,
                    });
            }
            (false, Some(listener)) => {
                self.remove_listener(target, &listener);
                cx.release(listener.callback);
            }
            _ => {}
        }
        Ok(HostValue::Undefined)
    }

    fn remove_listener(&self, node: Target, listener: &Listener) {
        listener.removed.set(true);
        if let Some(list) = self.listeners.borrow_mut().get_mut(&node) {
            list.retain(|other| !Rc::ptr_eq(&other.removed, &listener.removed));
        }
    }

    /// The function of event handler `on{kind}` of `target`, if set.
    fn handler_of(&self, target: Target, kind: &str) -> Option<Handle> {
        self.listeners.borrow().get(&target).and_then(|list| {
            list.iter()
                .find(|listener| listener.handler && *listener.kind == *kind)
                .map(|listener| listener.callback)
        })
    }

    /// Reads event handler `on{kind}` of `target`: its function, or `null`.
    fn get_handler(&self, target: Target, kind: &str) -> Result<HostValue, Error> {
        self.refuse_inline_handler(target, kind)?;
        Ok(match self.handler_of(target, kind) {
            Some(callback) => HostValue::Script(callback),
            None => HostValue::Null,
        })
    }

    /// Refuses an event handler written in the document, `<button
    /// onclick="...">` (or `<body onload="...">` for the window), which
    /// the engine does not compile yet.
    fn refuse_inline_handler(&self, target: Target, kind: &str) -> Result<(), Error> {
        let document = self.document.borrow();
        let element = match target {
            Target::Node(node) => Some(node),
            Target::Window => body(&document),
        };
        let name = format!("on{kind}");
        if let Some(element) = element
            && element_attribute(&document, element, &name).is_some()
        {
            return Err(unsupported(format!(
                "the event handler attribute `{name}` is not supported yet"
            )));
        }
        Ok(())
    }

    /// Sets event handler `on{kind}` of `target`: a function takes the
    /// place of the one before, or is added after the listeners already
    /// there; anything but an object removes it.
    fn set_handler(
        &self,
        cx: &mut HostContext<'_>,
        target: Target,
        kind: &str,
        value: &HostValue,
    ) -> Result<HostValue, Error> {
        let callback = match value {
            HostValue::Script(handle) if cx.is_function(*handle) => Some(*handle),
            HostValue::Script(_) | HostValue::Object(_) => {
                return Err(unsupported(
                    "an event handler that is not a function is not supported yet",
                ));
            }
            _ => None,
        };
        if callback.is_some() {
            self.refuse_image_listener(target, kind)?;
        }
        let mut listeners = self.listeners.borrow_mut();
        let list = listeners.entry(target).or_default();
        let existing = list
            .iter()
            .position(|listener| listener.handler && *listener.kind == *kind);
        match (existing, callback) {
            (Some(index), Some(callback)) => {
                cx.keep(callback);
                let old = std::mem::replace(&mut list[index].callback, callback);
                cx.release(old);
            }
            (None, Some(callback)) => {
                cx.keep(callback);
                list.push(Listener {
                    kind: Arc::from(kind),
                    callback,
                    capture: false,
                    once: false,
                    passive: false,
                    removed: Rc::new(Cell::new(false)),
                    handler: true,
                });
            }
            (Some(index), None) => {
                let listener = list.remove(index);
                listener.removed.set(true);
                cx.release(listener.callback);
            }
            (None, None) => {}
        }
        Ok(HostValue::Undefined)
    }

    /// Refuses an exception the window's `error` listeners would hear: the
    /// engine does not fire `ErrorEvent` yet.
    fn refuse_error_listeners(&self, error: &Error) -> Result<(), Error> {
        if error.kind() == ErrorKind::Uncaught && self.listens(Target::Window, "error") {
            return Err(unsupported(
                "an exception with `error` listeners on the window is not supported yet",
            ));
        }
        Ok(())
    }

    /// Whether `target` has listeners of `kind`, event handlers included.
    fn listens(&self, target: Target, kind: &str) -> bool {
        self.listeners
            .borrow()
            .get(&target)
            .is_some_and(|list| list.iter().any(|listener| *listener.kind == *kind))
    }

    /// Whether the page is a secure context, from the URL the embedder
    /// gave; `None` without one, or for a URL whose answer is not checked.
    fn secure_context(&self) -> Option<bool> {
        self.url.borrow().as_deref().and_then(url::is_secure)
    }

    /// A member of the document that reads the visibility the embedder
    /// gave, fixed for the page's life: refused without one.
    fn visibility_member(&self, name: &str) -> Result<HostValue, Error> {
        let Some(visibility) = self.visibility.get() else {
            return Err(unsupported(format!(
                "`{name}` of `Document` is not supported yet: the embedder gave the page no visibility"
            )));
        };
        let hidden = visibility == crate::Visibility::Hidden;
        Ok(match name {
            "hidden" | "webkitHidden" => HostValue::Boolean(hidden),
            _ => string(if hidden { "hidden" } else { "visible" }),
        })
    }

    /// A member of `Navigator`: the strings HTML fixes, what Nav is
    /// (no WebDriver, no PDF viewer, no `DNT` header), and what the
    /// embedder said of the browser, refused when it said nothing.
    ///
    /// `appVersion` follows HTML's rule for the Chrome and WebKit
    /// compatibility modes, which Chromium follows: the user agent without
    /// its `Mozilla/` prefix. `productSub` is `20030107` in both modes;
    /// `vendor`, which tells them apart, is refused.
    fn navigator_member(&self, name: &str) -> Result<HostValue, Error> {
        match name {
            "appCodeName" => return Ok(string("Mozilla")),
            "appName" => return Ok(string("Netscape")),
            "product" => return Ok(string("Gecko")),
            "productSub" => return Ok(string("20030107")),
            "vendorSub" => return Ok(string("")),
            "webdriver" | "pdfViewerEnabled" | "javaEnabled" => {
                return Ok(HostValue::Boolean(false));
            }
            "doNotTrack" => return Ok(HostValue::Null),
            // Chromium's value on Windows, 64-bit included; the others are
            // not checked.
            "platform" if cfg!(windows) => return Ok(string("Win32")),
            "userAgent" | "appVersion" | "onLine" | "cookieEnabled" => {}
            _ => {
                return Err(unsupported(format!(
                    "`{name}` of `Navigator` is not supported yet"
                )));
            }
        }
        let navigator = self.navigator.borrow();
        let Some(navigator) = navigator.as_ref() else {
            return Err(unsupported(format!(
                "`{name}` of `Navigator` is not supported yet: the embedder did not describe the browser"
            )));
        };
        match name {
            "userAgent" => Ok(string(navigator.user_agent.as_str())),
            "appVersion" => navigator
                .user_agent
                .strip_prefix("Mozilla/")
                .map(string)
                .ok_or_else(|| {
                    unsupported(
                        "`appVersion` of `Navigator` is not supported yet: the user agent does not start with `Mozilla/`",
                    )
                }),
            "onLine" => Ok(HostValue::Boolean(navigator.online)),
            _ => Ok(HostValue::Boolean(navigator.cookies)),
        }
    }

    /// A member of the window that reads the viewport the embedder gave:
    /// its size in CSS pixels, the document's scroll position, the ratio of
    /// device pixels to CSS pixels. Without a viewport, or for a size that
    /// is not a whole number of CSS pixels, whose rounding is not checked
    /// against Chromium, it is refused.
    fn viewport_member(&self, name: &str) -> Result<HostValue, Error> {
        let Some(viewport) = self.viewport.get() else {
            return Err(unsupported(format!(
                "`{name}` of `Window` is not supported yet: the embedder gave the page no viewport"
            )));
        };
        let whole = |value: f64| {
            if value.fract() == 0.0 && value >= 0.0 {
                Ok(HostValue::Number(value))
            } else {
                Err(unsupported(format!(
                    "`{name}` of `Window` is not supported yet: the viewport is not a whole number of CSS pixels"
                )))
            }
        };
        match name {
            "innerWidth" => whole(viewport.width),
            "innerHeight" => whole(viewport.height),
            "scrollX" | "pageXOffset" => Ok(HostValue::Number(viewport.scroll_x)),
            "scrollY" | "pageYOffset" => Ok(HostValue::Number(viewport.scroll_y)),
            "devicePixelRatio" => viewport
                .device_pixel_ratio
                .map(HostValue::Number)
                .ok_or_else(|| {
                    unsupported(
                        "`devicePixelRatio` of `Window` is not supported yet: the embedder did not give it",
                    )
                }),
            _ => Err(unsupported(format!(
                "`{name}` of `Window` is not supported yet"
            ))),
        }
    }

    /// An attribute of `performance.timing`: whole milliseconds since the
    /// epoch on the realm's clock, or 0 for what has not come.
    ///
    /// The navigation starts with the realm, at the clock's origin, as
    /// `performance.now()` counts from it; Chromium's `navigationStart` is
    /// its `timeOrigin` rounded down, and the realm's origin is whole. The
    /// document was fetched before: the page knows nothing of that fetch,
    /// so its phases are given that same instant, as Chromium gives
    /// `fetchStart` to the lookup and the connection of a connection it
    /// reuses. There is no previous document, whose unloading would be
    /// timed. Whether the fetch went through redirects, and whether it was
    /// secure, the page does not know: those attributes are refused.
    fn timing_member(&self, cx: &HostContext<'_>, name: &str) -> Result<HostValue, Error> {
        let origin = cx.time_origin();
        let milestones = self.milestones.borrow();
        let at = |moment: Option<f64>| moment.map_or(0.0, |now| origin + now.floor());
        let value = match name {
            "navigationStart" | "fetchStart" | "domainLookupStart" | "domainLookupEnd"
            | "connectStart" | "connectEnd" | "requestStart" | "responseStart" | "responseEnd"
            | "domLoading" => origin,
            "unloadEventStart" | "unloadEventEnd" => 0.0,
            "domInteractive" => at(milestones.dom_interactive),
            "domContentLoadedEventStart" => at(milestones.content_loaded_start),
            "domContentLoadedEventEnd" => at(milestones.content_loaded_end),
            "domComplete" => at(milestones.dom_complete),
            "loadEventStart" => at(milestones.load_start),
            "loadEventEnd" => at(milestones.load_end),
            "redirectStart" | "redirectEnd" => {
                return Err(unsupported(format!(
                    "`{name}` of `PerformanceTiming` is not supported yet: the page does not know whether its document came through redirects"
                )));
            }
            "secureConnectionStart" => {
                return Err(unsupported(
                    "`secureConnectionStart` of `PerformanceTiming` is not supported yet: the page does not know whether its document came over a secure connection",
                ));
            }
            _ => {
                return Err(unsupported(format!(
                    "`{name}` of `PerformanceTiming` is not supported yet"
                )));
            }
        };
        Ok(HostValue::Number(value))
    }

    /// `initEvent(type, bubbles, cancelable)`: gives the event its type and
    /// flags and clears its cancelation and the stops, unless it is being
    /// dispatched; its target stays, as in Chromium.
    fn init_event(
        &self,
        cx: &mut HostContext<'_>,
        event: u64,
        args: &[HostValue],
    ) -> Result<HostValue, Error> {
        let Some(kind) = args.first() else {
            return Err(arguments_needed("initEvent", "Event", 1, 0));
        };
        let kind = cx.to_string(kind)?;
        let bubbles = args.get(1).is_some_and(truthy);
        let cancelable = args.get(2).is_some_and(truthy);
        let mut events = self.events.borrow_mut();
        let Some(state) = events.get_mut(&event) else {
            return Err(unsupported("an event the page forgot"));
        };
        if !state.dispatching {
            state.initialized = true;
            state.stop = false;
            state.stop_immediate = false;
            state.canceled = false;
            state.trusted = false;
            state.kind = kind;
            state.bubbles = bubbles;
            state.cancelable = cancelable;
        }
        Ok(HostValue::Undefined)
    }

    /// A member of `Event` or `MouseEvent`.
    fn event_member(&self, member: Member, event: u64) -> Result<HostValue, Error> {
        let mut events = self.events.borrow_mut();
        let Some(state) = events.get_mut(&event) else {
            return Err(unsupported("an event the page forgot"));
        };
        let document = self.document.borrow();
        Ok(match member.name {
            "type" => HostValue::String(Arc::clone(&state.kind)),
            "target" | "srcElement" => target_value(&document, state.target),
            "currentTarget" => target_value(&document, state.current),
            "eventPhase" => HostValue::Number(f64::from(state.phase)),
            "bubbles" => HostValue::Boolean(state.bubbles),
            "cancelable" => HostValue::Boolean(state.cancelable),
            "composed" => HostValue::Boolean(state.composed),
            "isTrusted" => HostValue::Boolean(state.trusted),
            "defaultPrevented" => HostValue::Boolean(state.canceled),
            "timeStamp" => HostValue::Number(state.time_stamp),
            "preventDefault" => {
                if state.cancelable && !state.in_passive {
                    state.canceled = true;
                }
                HostValue::Undefined
            }
            "stopPropagation" => {
                state.stop = true;
                HostValue::Undefined
            }
            "stopImmediatePropagation" => {
                state.stop = true;
                state.stop_immediate = true;
                HostValue::Undefined
            }
            name => {
                return Err(unsupported(format!(
                    "`{name}` of events is not supported yet"
                )));
            }
        })
    }
}

/// The HTML of the body's children, on the realm's thread.
pub(crate) fn body_html() -> String {
    DOM.with(|dom| {
        let dom = dom.borrow();
        let Some(dom) = dom.as_ref() else {
            return String::new();
        };
        let document = dom.document.borrow();
        match body(&document) {
            Some(body) => nav_dom::serialize_children(&document, body),
            None => String::new(),
        }
    })
}

impl Dom {
    /// Parses `html` and makes the host of the realm being started.
    pub(crate) fn install(html: &str) -> Rc<dyn Host> {
        let parsed = nav_html::parse_with_options(
            html,
            nav_html::ParseOptions::default().scripting_enabled(true),
        );
        let dom = Rc::new(Dom {
            document: RefCell::new(parsed.into_document()),
            listeners: RefCell::new(HashMap::new()),
            events: RefCell::new(HashMap::new()),
            next_event: Cell::new(0),
            clicking: RefCell::new(HashSet::new()),
            milestones: RefCell::new(Milestones::default()),
            viewport: Cell::new(None),
            embedder: Cell::new(false),
            depth: Cell::new(0),
            visibility: Cell::new(None),
            navigator: RefCell::new(None),
            trusted: RefCell::new(trusted::Trusted::default()),
            url: RefCell::new(None),
            observers: RefCell::new(HashMap::new()),
            next_observer: Cell::new(0),
            blobs: RefCell::new(HashMap::new()),
            next_blob: Cell::new(0),
        });
        DOM.with(|slot| *slot.borrow_mut() = Some(Rc::clone(&dom)));
        dom
    }
}

fn node_id(object: HostObject) -> Option<NodeId> {
    usize::try_from(object.id)
        .ok()
        .and_then(nav_dom::NodeId::from_arena_index)
}

/// The class of the wrapper of `node`.
fn class_of(document: &Document, node: NodeId) -> u32 {
    match document.node(node).map(nav_dom::Node::data) {
        Some(NodeData::Document) => HTML_DOCUMENT,
        Some(NodeData::Element(element)) => match element.namespace() {
            HTML_NAMESPACE => html_class(element.name()),
            SVG_NAMESPACE => svg_class(element.name()),
            MATHML_NAMESPACE => MATHML_ELEMENT,
            _ => ELEMENT,
        },
        Some(NodeData::Text(_)) => TEXT,
        Some(NodeData::Comment(_)) => COMMENT,
        Some(NodeData::Doctype(_)) | None => DOCUMENT_TYPE,
    }
}

fn wrap(document: &Document, node: Option<NodeId>) -> HostValue {
    match node {
        Some(node) => HostValue::Object(HostObject {
            class: class_of(document, node),
            id: node.index() as u64,
        }),
        None => HostValue::Null,
    }
}

fn string(text: impl Into<Arc<str>>) -> HostValue {
    HostValue::String(text.into())
}

fn is_element(document: &Document, node: NodeId) -> bool {
    matches!(
        document.node(node).map(nav_dom::Node::data),
        Some(NodeData::Element(_))
    )
}

fn is_html_element(document: &Document, node: NodeId) -> bool {
    matches!(
        document.node(node).map(nav_dom::Node::data),
        Some(NodeData::Element(element)) if element.namespace() == HTML_NAMESPACE
    )
}

fn parent(document: &Document, node: NodeId) -> Option<NodeId> {
    document.node(node).and_then(nav_dom::Node::parent)
}

/// The elements under `root` in tree order, `root` excluded.
fn descendants(document: &Document, root: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = document.children(root).collect();
    stack.reverse();
    while let Some(node) = stack.pop() {
        out.push(node);
        let mut children: Vec<NodeId> = document.children(node).collect();
        children.reverse();
        stack.extend(children);
    }
    out
}

fn document_element(document: &Document) -> Option<NodeId> {
    document
        .children(document.root())
        .find(|child| is_element(document, *child))
}

fn child_named(document: &Document, parent: NodeId, name: &str) -> Option<NodeId> {
    document.children(parent).find(|child| {
        matches!(
            document.node(*child).map(nav_dom::Node::data),
            Some(NodeData::Element(element))
                if element.namespace() == HTML_NAMESPACE && element.name() == name
        )
    })
}

/// The accessors of a class, then its event handlers (`onclick`...).
fn with_handlers(
    mut accessors: Vec<(&'static str, bool)>,
    handlers: &[&'static str],
) -> Vec<(&'static str, bool)> {
    accessors.extend(handlers.iter().map(|name| (*name, true)));
    accessors
}

/// The event type of event handler `name`, as `onclick` handles `click`.
fn handler_kind(name: &str) -> Option<&str> {
    name.strip_prefix("on")
}

fn body(document: &Document) -> Option<NodeId> {
    child_named(document, document_element(document)?, "body")
}

/// The text of a node, as `textContent` reads it: the data of a text or a
/// comment, the text of an element's descendants, `null` otherwise.
fn text_content(document: &Document, node: NodeId) -> HostValue {
    match document.node(node).map(nav_dom::Node::data) {
        Some(NodeData::Text(text) | NodeData::Comment(text)) => string(&**text),
        Some(NodeData::Element(_)) => {
            let mut out = String::new();
            for descendant in descendants(document, node) {
                if let Some(NodeData::Text(text)) =
                    document.node(descendant).map(nav_dom::Node::data)
                {
                    out.push_str(text);
                }
            }
            string(out)
        }
        _ => HostValue::Null,
    }
}

fn element_attribute<'a>(document: &'a Document, node: NodeId, name: &str) -> Option<&'a str> {
    match document.node(node).map(nav_dom::Node::data) {
        Some(NodeData::Element(element)) => element.attribute(name),
        _ => None,
    }
}

/// An attribute name as an HTML element takes it: in ASCII lowercase.
/// Names that are not valid XML names would throw a `DOMException`.
fn attribute_name(
    document: &Document,
    node: NodeId,
    name: &str,
    op: &str,
) -> Result<String, Error> {
    let valid = !name.is_empty()
        && !name
            .chars()
            .any(|ch| ch.is_whitespace() || matches!(ch, '"' | '\'' | '>' | '/' | '=' | '\0'));
    if !valid {
        return Err(unsupported(format!(
            "`{op}` with an invalid attribute name throws a DOMException, which is not supported yet"
        )));
    }
    Ok(if is_html_element(document, node) {
        name.to_ascii_lowercase()
    } else {
        name.to_owned()
    })
}

/// The node an argument stands for, or V8's `TypeError` for anything else.
fn node_argument(
    value: &HostValue,
    op: &str,
    interface: &str,
    index: usize,
) -> Result<NodeId, Error> {
    match value {
        HostValue::Object(object) if is_node_class(object.class) => {
            node_id(*object).ok_or_else(|| unsupported("an unknown node"))
        }
        _ => Err(script_error(
            "TypeError",
            &format!(
                "Failed to execute '{op}' on '{interface}': parameter {index} is not of type 'Node'."
            ),
        )),
    }
}

/// Whether objects of `class` are events.
fn is_event_class(class: u32) -> bool {
    matches!(
        class,
        EVENT | UI_EVENT | MOUSE_EVENT | POINTER_EVENT | CUSTOM_EVENT | MESSAGE_EVENT
    )
}

/// Whether objects of `class` are nodes.
fn is_node_class(class: u32) -> bool {
    class >= FIRST_GENERATED
        || matches!(
            class,
            NODE | DOCUMENT
                | HTML_DOCUMENT
                | ELEMENT
                | HTML_ELEMENT
                | CHARACTER_DATA
                | TEXT
                | COMMENT
                | DOCUMENT_TYPE
                | SVG_ELEMENT
                | MATHML_ELEMENT
        )
}

fn arguments_needed(op: &str, interface: &str, needed: usize, given: usize) -> Error {
    script_error(
        "TypeError",
        &format!(
            "Failed to execute '{op}' on '{interface}': {needed} argument{} required, but only {given} present.",
            if needed == 1 { "" } else { "s" }
        ),
    )
}

/// How far a selector list looks around the element it matches.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// At the element and its ancestors: types, ids, classes, `*`, and the
    /// descendant and child combinators.
    Up,
    /// At the siblings before them too.
    Back,
    /// At the siblings after them too (`:last-child`, `:only-of-type`...)
    /// and at the children (`:empty`).
    Around,
    /// Down the tree too (`:has()`).
    Down,
}

/// A selector list, and how far it looks.
fn selector(cx: &mut HostContext<'_>, value: &HostValue) -> Result<(SelectorList, Reach), Error> {
    let text = cx.to_string(value)?;
    let list = SelectorList::parse(&text).map_err(|_| {
        unsupported(format!(
            "the selector `{text}` is not supported yet, or invalid, which throws a DOMException"
        ))
    })?;
    let lower = text.to_ascii_lowercase();
    let plain = text.chars().all(|ch| {
        ch.is_ascii_alphanumeric()
            || ch.is_ascii_whitespace()
            || matches!(ch, '-' | '_' | '#' | '.' | '*' | ',' | '>')
    });
    let reach = if plain {
        Reach::Up
    } else if lower.contains(":has(") || text.contains('\\') {
        Reach::Down
    } else if lower.contains("last") || lower.contains("only") || lower.contains("empty") {
        Reach::Around
    } else {
        Reach::Back
    };
    Ok((list, reach))
}

/// Whether the rendering engine, which finds some elements by their name
/// alone, would take an element named `name` outside HTML for the HTML
/// one in what it draws or loads: `body` (`nav-layout`'s tree, the
/// canvas's background), `base` (the document's base URL) and `img`
/// (`nav-engine`'s images). The parser never makes those outside HTML.
/// (`a`, `area` and `title` are read by name too, for the target of a
/// click and the window's title, which scripts do not see.)
fn read_by_name(name: &str) -> bool {
    ["body", "base", "img"]
        .iter()
        .any(|known| name.eq_ignore_ascii_case(known))
}

/// A qualified name `createElementNS` takes without a prefix, among those
/// whose outcome was checked in Chromium: an ASCII letter, then ASCII
/// letters, digits, `-`, `.` and `_`. Chromium 156 takes more (`a<b`, `é`)
/// and rejects others; those are refused.
fn plain_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|ch| ch.is_ascii_alphabetic())
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '.' | '_'))
}

/// The elements a selector cannot be matched against exactly: the engine's
/// selectors match HTML elements only, so an element outside HTML (SVG,
/// MathML, another namespace) is never matched, nor seen as a sibling or
/// an ancestor. The elements whose match could look at one, in the tree of
/// `node`: it and its descendants for a selector that looks [`Reach::Up`];
/// the siblings after it with theirs too for one that looks
/// [`Reach::Back`]; its parent's descendants for one that looks
/// [`Reach::Around`]; everything for one that looks [`Reach::Down`].
fn outside_selectors(document: &Document, node: NodeId, reach: Reach) -> HashSet<NodeId> {
    // The tree `node` is in: the document's, or a detached one.
    let mut top = node;
    while let Some(next) = parent(document, top) {
        top = next;
    }
    let mut all = descendants(document, top);
    all.push(top);
    let foreign: Vec<NodeId> = all
        .iter()
        .copied()
        .filter(|node| is_element(document, *node) && !is_html_element(document, *node))
        .collect();
    let mut out = HashSet::new();
    if foreign.is_empty() {
        return out;
    }
    if reach == Reach::Down {
        out.extend(all);
        return out;
    }
    for node in foreign {
        let taint = |root: NodeId, out: &mut HashSet<NodeId>| {
            if out.insert(root) {
                out.extend(descendants(document, root));
            }
        };
        match (reach, parent(document, node)) {
            (Reach::Up, _) => taint(node, &mut out),
            (Reach::Around, Some(parent)) => taint(parent, &mut out),
            _ => {
                let mut current = Some(node);
                while let Some(sibling) = current {
                    taint(sibling, &mut out);
                    current = document.node(sibling).and_then(nav_dom::Node::next_sibling);
                }
            }
        }
    }
    out
}

fn refuse_foreign_selector() -> Error {
    unsupported("matching selectors near an element outside HTML is not supported yet")
}

/// Whether `node` may receive `child`: what the pre-insertion validity
/// checks of the DOM standard allow without a `DOMException`.
fn check_insertion(
    document: &Document,
    parent: NodeId,
    child: NodeId,
    op: &str,
) -> Result<(), Error> {
    let refused = || {
        unsupported(format!(
            "this `{op}` throws a DOMException, which is not supported yet"
        ))
    };
    let mut ancestor = Some(parent);
    while let Some(node) = ancestor {
        if node == child {
            return Err(refused());
        }
        ancestor = self::parent(document, node);
    }
    let parent_data = document.node(parent).map(nav_dom::Node::data);
    let child_data = document.node(child).map(nav_dom::Node::data);
    match (parent_data, child_data) {
        (
            Some(NodeData::Element(_)),
            Some(NodeData::Element(_) | NodeData::Text(_) | NodeData::Comment(_)),
        ) => Ok(()),
        // A document keeps one element, and no text.
        (Some(NodeData::Document), Some(NodeData::Comment(_))) => Ok(()),
        _ => Err(refused()),
    }
}

impl Host for Dom {
    fn classes(&self) -> Vec<HostClass> {
        let mut classes = vec![
            class(
                "EventTarget",
                None,
                vec![
                    ("addEventListener", 2),
                    ("removeEventListener", 2),
                    ("dispatchEvent", 1),
                ],
                vec![],
            ),
            class(
                "Node",
                Some(EVENT_TARGET),
                vec![
                    ("appendChild", 1),
                    ("removeChild", 1),
                    ("insertBefore", 2),
                    ("contains", 1),
                    ("hasChildNodes", 0),
                ],
                vec![
                    ("nodeType", false),
                    ("nodeName", false),
                    ("parentNode", false),
                    ("parentElement", false),
                    ("firstChild", false),
                    ("lastChild", false),
                    ("previousSibling", false),
                    ("nextSibling", false),
                    ("textContent", true),
                ],
            ),
            {
                // `location` is the document's own property, unforgeable.
                let mut document = class(
                    "Document",
                    Some(NODE),
                    vec![
                        ("getElementById", 1),
                        ("querySelector", 1),
                        ("createElement", 1),
                        ("createElementNS", 2),
                        ("createEvent", 1),
                        ("createTextNode", 1),
                        ("createComment", 1),
                    ],
                    with_handlers(
                        vec![
                            ("documentElement", false),
                            ("head", false),
                            ("body", false),
                            ("title", true),
                            ("hidden", false),
                            ("visibilityState", false),
                            ("webkitVisibilityState", false),
                            ("webkitHidden", false),
                        ],
                        DOCUMENT_HANDLERS,
                    ),
                );
                document.unprovided.push("location");
                document.unforgeable.push("location");
                document
            },
            class(
                "Element",
                Some(NODE),
                vec![
                    ("getAttribute", 1),
                    ("setAttribute", 2),
                    ("removeAttribute", 1),
                    ("hasAttribute", 1),
                    ("querySelector", 1),
                    ("matches", 1),
                    ("closest", 1),
                ],
                with_handlers(
                    vec![
                        ("namespaceURI", false),
                        ("prefix", false),
                        ("localName", false),
                        ("tagName", false),
                        ("id", true),
                        ("className", true),
                        ("innerHTML", true),
                        ("firstElementChild", false),
                        ("lastElementChild", false),
                        ("previousElementSibling", false),
                        ("nextElementSibling", false),
                        ("childElementCount", false),
                    ],
                    ELEMENT_HANDLERS,
                ),
            ),
            class(
                "HTMLElement",
                Some(ELEMENT),
                vec![("click", 0)],
                with_handlers(vec![], HTML_ELEMENT_HANDLERS),
            ),
            class(
                "CharacterData",
                Some(NODE),
                vec![],
                vec![("data", true), ("length", false)],
            ),
            class("Text", Some(CHARACTER_DATA), vec![], vec![]),
            class("Comment", Some(CHARACTER_DATA), vec![], vec![]),
            class("DocumentType", Some(NODE), vec![], vec![("name", false)]),
            HostClass {
                transient: true,
                unforgeable: vec!["isTrusted"],
                ..class(
                    "Event",
                    None,
                    vec![
                        ("initEvent", 1),
                        ("preventDefault", 0),
                        ("stopPropagation", 0),
                        ("stopImmediatePropagation", 0),
                    ],
                    vec![
                        ("type", false),
                        ("target", false),
                        ("srcElement", false),
                        ("currentTarget", false),
                        ("eventPhase", false),
                        ("bubbles", false),
                        ("cancelable", false),
                        ("composed", false),
                        ("isTrusted", false),
                        ("defaultPrevented", false),
                        ("timeStamp", false),
                    ],
                )
            },
            HostClass {
                transient: true,
                ..class("MouseEvent", Some(UI_EVENT), vec![], vec![])
            },
            {
                let mut window = class(
                    "Window",
                    Some(WINDOW_PROPERTIES),
                    vec![("postMessage", 1)],
                    with_handlers(
                        vec![
                            ("document", false),
                            ("window", false),
                            ("self", false),
                            ("frames", false),
                            ("parent", false),
                            ("top", false),
                            ("performance", false),
                            ("navigator", false),
                            ("trustedTypes", false),
                            ("isSecureContext", false),
                            ("innerWidth", false),
                            ("innerHeight", false),
                            ("scrollX", false),
                            ("scrollY", false),
                            ("pageXOffset", false),
                            ("pageYOffset", false),
                            ("devicePixelRatio", false),
                        ],
                        WINDOW_HANDLERS,
                    ),
                );
                // Chromium has them on the window itself, `[Global]`; the
                // others are refused as globals.
                window.unprovided.extend_from_slice(WINDOW_UNPROVIDED);
                window
            },
            class(
                "Performance",
                Some(EVENT_TARGET),
                vec![("now", 0)],
                vec![("timing", false)],
            ),
            // `toJSON`, refused, reads `redirectStart`, `redirectEnd` and
            // `secureConnectionStart`, which are refused too.
            class(
                "PerformanceTiming",
                None,
                vec![],
                TIMING_ATTRIBUTES
                    .iter()
                    .map(|name| (*name, false))
                    .collect(),
            ),
            class(
                "SVGElement",
                Some(ELEMENT),
                vec![],
                with_handlers(vec![], HTML_ELEMENT_HANDLERS),
            ),
            class(
                "MathMLElement",
                Some(ELEMENT),
                vec![],
                with_handlers(vec![], HTML_ELEMENT_HANDLERS),
            ),
            class("HTMLDocument", Some(DOCUMENT), vec![], vec![]),
            HostClass {
                transient: true,
                ..class("UIEvent", Some(EVENT), vec![], vec![])
            },
            HostClass {
                transient: true,
                ..class("PointerEvent", Some(MOUSE_EVENT), vec![], vec![])
            },
            class("WindowProperties", Some(EVENT_TARGET), vec![], vec![]),
            class(
                "Navigator",
                None,
                vec![("javaEnabled", 0)],
                NAVIGATOR_ACCESSORS
                    .iter()
                    .map(|name| (*name, false))
                    .collect(),
            ),
        ];
        classes.extend(trusted::classes());
        classes.push(HostClass {
            transient: true,
            ..class(
                "CustomEvent",
                Some(EVENT),
                vec![("initCustomEvent", 1)],
                vec![("detail", false)],
            )
        });
        classes.push(ua_data::ua_data_class());
        classes.extend(observer::classes());
        classes.push(blob::blob_class());
        classes.push(message::message_event_class());
        // The interfaces of HTML and SVG elements below `HTMLElement` and
        // `SVGElement`, whose own members are all refused.
        for interface in generated() {
            let parent = class_index(interface.parent);
            classes.push(class(interface.name, parent, vec![], vec![]));
        }
        classes
    }

    fn release(&self, object: HostObject) {
        // Each transient class numbers its objects on its own.
        if is_event_class(object.class) {
            self.events.borrow_mut().remove(&object.id);
        } else if trusted::is_value_class(object.class) {
            self.trusted.borrow_mut().release(object.id);
        } else if object.class == INTERSECTION_OBSERVER {
            self.observers.borrow_mut().remove(&object.id);
        } else if object.class == BLOB {
            self.blobs.borrow_mut().remove(&object.id);
        }
    }

    fn globals(&self) -> Vec<(&'static str, HostValue)> {
        Vec::new()
    }

    fn global(&self) -> Option<HostObject> {
        Some(THE_WINDOW)
    }

    fn named_constructors(&self) -> Vec<(&'static str, u32, u32)> {
        class_index("HTMLImageElement")
            .map(|class| vec![("Image", class, 0)])
            .unwrap_or_default()
    }

    fn refused_globals(&self) -> Vec<&'static str> {
        crate::interfaces::WINDOW_NAMES.split(' ').collect()
    }

    fn construct(
        &self,
        cx: &mut HostContext<'_>,
        name: &'static str,
        args: Vec<HostValue>,
    ) -> Result<HostValue, Error> {
        match name {
            "Event" => self.construct_event(cx, &args, EVENT),
            "CustomEvent" => self.construct_event(cx, &args, CUSTOM_EVENT),
            "IntersectionObserver" => self.construct_observer(cx, &args),
            "Blob" => self.construct_blob(cx, &args),
            "Image" => self.construct_image(cx, &args),
            // `optional DOMString data = ""`.
            "Text" | "Comment" => {
                let data = match args.first() {
                    None | Some(HostValue::Undefined) => Arc::from(""),
                    Some(value) => dom_string(cx, value, name)?,
                };
                let mut document = self.document.borrow_mut();
                let node = if name == "Text" {
                    document.create_text(&*data)
                } else {
                    document.create_comment(&*data)
                };
                Ok(wrap(&document, Some(node)))
            }
            _ => Err(unsupported(format!(
                "constructing `{name}` is not supported yet"
            ))),
        }
    }

    fn replaceable(&self) -> Vec<&'static str> {
        WINDOW_REPLACEABLE.to_vec()
    }

    fn invoke(
        &self,
        cx: &mut HostContext<'_>,
        member: Member,
        this: HostObject,
        args: Vec<HostValue>,
    ) -> Result<HostValue, Error> {
        if member.class == EVENT {
            if member.name == "initEvent" {
                return self.init_event(cx, this.id, &args);
            }
            return self.event_member(member, this.id);
        }
        if member.class == CUSTOM_EVENT {
            return self.custom_event_member(cx, member, this.id, &args);
        }
        if member.class == MESSAGE_EVENT {
            return self.message_event_member(cx, member);
        }
        if member.class == PERFORMANCE_TIMING {
            return self.timing_member(cx, member.name);
        }
        if member.class == NAVIGATOR {
            if member.name == "userAgentData" {
                return self.user_agent_data(cx);
            }
            return self.navigator_member(member.name);
        }
        if member.class == NAVIGATOR_UA_DATA {
            return self.ua_data_member(cx, member, &args);
        }
        if member.class == INTERSECTION_OBSERVER {
            return self.observer_member(cx, member, this.id, &args);
        }
        if member.class == BLOB {
            return self.blob_member(cx, member, this.id, &args);
        }
        if trusted::is_class(member.class) {
            return self.trusted_member(cx, member, this, &args);
        }
        if member.class == PERFORMANCE {
            return match member.name {
                // The realm's clock, which is virtual.
                "now" => Ok(HostValue::Number(cx.now())),
                // One object, made on first use and kept.
                "timing" => Ok(HostValue::Object(HostObject {
                    class: PERFORMANCE_TIMING,
                    id: 0,
                })),
                name => Err(unsupported(format!(
                    "`{name}` of `Performance` is not supported yet"
                ))),
            };
        }
        if this.class == WINDOW {
            return match (member.name, member.access) {
                ("addEventListener" | "removeEventListener", Access::Call) => {
                    self.listener_member(cx, member, Target::Window, &args)
                }
                ("dispatchEvent", Access::Call) => self.dispatch_member(cx, Target::Window, &args),
                ("postMessage", Access::Call) => self.post_message(cx, &args),
                ("document", Access::Get) => {
                    let document = self.document.borrow();
                    Ok(wrap(&document, Some(document.root())))
                }
                ("window" | "self" | "frames" | "parent" | "top", Access::Get) => {
                    Ok(HostValue::Object(THE_WINDOW))
                }
                ("performance", Access::Get) => Ok(HostValue::Object(HostObject {
                    class: PERFORMANCE,
                    id: 0,
                })),
                ("navigator", Access::Get) => Ok(HostValue::Object(THE_NAVIGATOR)),
                ("trustedTypes", Access::Get) => Ok(HostValue::Object(trusted::THE_FACTORY)),
                ("isSecureContext", Access::Get) => match self.secure_context() {
                    Some(secure) => Ok(HostValue::Boolean(secure)),
                    None => Err(unsupported(
                        "`isSecureContext` of the window is not supported yet: the embedder gave no URL, or one whose answer is not checked",
                    )),
                },
                (name, Access::Get) if WINDOW_REPLACEABLE.contains(&name) => {
                    self.viewport_member(name)
                }
                (name, Access::Get) if handler_kind(name).is_some() => {
                    self.get_handler(Target::Window, handler_kind(name).unwrap_or(""))
                }
                (name, Access::Set) if handler_kind(name).is_some() => {
                    let value = args.first().cloned().unwrap_or(HostValue::Undefined);
                    self.set_handler(cx, Target::Window, handler_kind(name).unwrap_or(""), &value)
                }
                (name, _) => Err(unsupported(format!(
                    "`{name}` of the window is not supported yet"
                ))),
            };
        }
        // `performance` is an `EventTarget` too, but not a node.
        if !is_node_class(this.class) {
            return Err(unsupported(format!(
                "`{}` of this object is not supported yet",
                member.name
            )));
        }
        let node = node_id(this).ok_or_else(|| unsupported("an unknown node"))?;
        let arg = |index: usize| args.get(index).cloned().unwrap_or(HostValue::Undefined);
        let interface = match member.class {
            EVENT_TARGET => "EventTarget",
            DOCUMENT => "Document",
            ELEMENT => "Element",
            CHARACTER_DATA => "CharacterData",
            _ => "Node",
        };
        let need = |count: usize| {
            if args.len() < count {
                Err(arguments_needed(member.name, interface, count, args.len()))
            } else {
                Ok(())
            }
        };
        if let Some(kind) = handler_kind(member.name)
            && matches!(member.access, Access::Get | Access::Set)
        {
            // `<body>` forwards these to the window.
            let forwarded = matches!(
                kind,
                "blur" | "error" | "focus" | "load" | "resize" | "scroll"
            ) && body(&self.document.borrow()) == Some(node);
            if forwarded {
                return Err(unsupported(format!(
                    "`{}` of the body is not supported yet",
                    member.name
                )));
            }
            return match member.access {
                Access::Get => self.get_handler(Target::Node(node), kind),
                _ => self.set_handler(cx, Target::Node(node), kind, &arg(0)),
            };
        }
        match (member.name, member.access) {
            // Node: the tree.
            ("nodeType", Access::Get) => {
                let document = self.document.borrow();
                Ok(HostValue::Number(
                    match document.node(node).map(nav_dom::Node::data) {
                        Some(NodeData::Element(_)) => 1.0,
                        Some(NodeData::Text(_)) => 3.0,
                        Some(NodeData::Comment(_)) => 8.0,
                        Some(NodeData::Document) => 9.0,
                        _ => 10.0,
                    },
                ))
            }
            ("nodeName" | "tagName", Access::Get) => {
                let document = self.document.borrow();
                Ok(string(match document.node(node).map(nav_dom::Node::data) {
                    Some(NodeData::Element(element)) if element.namespace() == HTML_NAMESPACE => {
                        element.name().to_ascii_uppercase()
                    }
                    Some(NodeData::Element(element)) => element.name().to_owned(),
                    Some(NodeData::Text(_)) => "#text".to_owned(),
                    Some(NodeData::Comment(_)) => "#comment".to_owned(),
                    Some(NodeData::Document) => "#document".to_owned(),
                    Some(NodeData::Doctype(doctype)) => doctype.name().to_owned(),
                    None => String::new(),
                }))
            }
            ("parentNode", Access::Get) => {
                let document = self.document.borrow();
                Ok(wrap(&document, parent(&document, node)))
            }
            ("parentElement", Access::Get) => {
                let document = self.document.borrow();
                let parent =
                    parent(&document, node).filter(|parent| is_element(&document, *parent));
                Ok(wrap(&document, parent))
            }
            ("firstChild" | "lastChild" | "previousSibling" | "nextSibling", Access::Get) => {
                let document = self.document.borrow();
                let data = document.node(node);
                let found = match member.name {
                    "firstChild" => data.and_then(nav_dom::Node::first_child),
                    "lastChild" => data.and_then(nav_dom::Node::last_child),
                    "previousSibling" => data.and_then(nav_dom::Node::previous_sibling),
                    _ => data.and_then(nav_dom::Node::next_sibling),
                };
                Ok(wrap(&document, found))
            }
            ("hasChildNodes", Access::Call) => {
                let document = self.document.borrow();
                Ok(HostValue::Boolean(document.children(node).next().is_some()))
            }
            ("contains", Access::Call) => {
                need(1)?;
                let other = match arg(0) {
                    HostValue::Null => return Ok(HostValue::Boolean(false)),
                    other => node_argument(&other, "contains", "Node", 1)?,
                };
                let document = self.document.borrow();
                let mut current = Some(other);
                while let Some(candidate) = current {
                    if candidate == node {
                        return Ok(HostValue::Boolean(true));
                    }
                    current = parent(&document, candidate);
                }
                Ok(HostValue::Boolean(false))
            }
            ("textContent", Access::Get) => Ok(text_content(&self.document.borrow(), node)),
            ("textContent", Access::Set) => {
                let text = match arg(0) {
                    HostValue::Null => Arc::from(""),
                    other => cx.to_string(&other)?,
                };
                let mut document = self.document.borrow_mut();
                match document.node(node).map(nav_dom::Node::data) {
                    Some(NodeData::Text(_) | NodeData::Comment(_)) => {
                        document
                            .set_character_data(node, &text)
                            .map_err(tree_error)?;
                    }
                    Some(NodeData::Element(_)) => {
                        let children: Vec<NodeId> = document.children(node).collect();
                        for child in children {
                            document.detach(child).map_err(tree_error)?;
                        }
                        if !text.is_empty() {
                            let child = document.create_text(&*text);
                            document.append_child(node, child).map_err(tree_error)?;
                        }
                    }
                    _ => {}
                }
                Ok(HostValue::Undefined)
            }
            ("appendChild", Access::Call) => {
                need(1)?;
                let child = node_argument(&arg(0), "appendChild", "Node", 1)?;
                let mut document = self.document.borrow_mut();
                check_insertion(&document, node, child, "appendChild")?;
                document.append_child(node, child).map_err(tree_error)?;
                Ok(arg(0))
            }
            ("insertBefore", Access::Call) => {
                need(2)?;
                let child = node_argument(&arg(0), "insertBefore", "Node", 1)?;
                let reference = match arg(1) {
                    HostValue::Null => None,
                    other => Some(node_argument(&other, "insertBefore", "Node", 2)?),
                };
                let mut document = self.document.borrow_mut();
                check_insertion(&document, node, child, "insertBefore")?;
                match reference {
                    None => document.append_child(node, child).map_err(tree_error)?,
                    Some(reference) if parent(&document, reference) == Some(node) => {
                        if reference != child {
                            document
                                .insert_before(reference, child)
                                .map_err(tree_error)?;
                        }
                    }
                    Some(_) => {
                        return Err(unsupported(
                            "this `insertBefore` throws a DOMException, which is not supported yet",
                        ));
                    }
                }
                Ok(arg(0))
            }
            ("removeChild", Access::Call) => {
                need(1)?;
                let child = node_argument(&arg(0), "removeChild", "Node", 1)?;
                let mut document = self.document.borrow_mut();
                if parent(&document, child) != Some(node) {
                    return Err(unsupported(
                        "this `removeChild` throws a DOMException, which is not supported yet",
                    ));
                }
                document.detach(child).map_err(tree_error)?;
                Ok(arg(0))
            }

            // EventTarget.
            ("addEventListener" | "removeEventListener", Access::Call) => {
                self.listener_member(cx, member, Target::Node(node), &args)
            }
            ("dispatchEvent", Access::Call) => self.dispatch_member(cx, Target::Node(node), &args),
            ("click", Access::Call) => {
                self.click(cx, node, false)?;
                Ok(HostValue::Undefined)
            }

            // Document.
            (
                "visibilityState" | "hidden" | "webkitVisibilityState" | "webkitHidden",
                Access::Get,
            ) => self.visibility_member(member.name),
            ("documentElement", Access::Get) => {
                let document = self.document.borrow();
                Ok(wrap(&document, document_element(&document)))
            }
            ("head" | "body", Access::Get) => {
                let document = self.document.borrow();
                let found = document_element(&document)
                    .and_then(|root| child_named(&document, root, member.name));
                Ok(wrap(&document, found))
            }
            ("title", Access::Get) => {
                let document = self.document.borrow();
                let title = descendants(&document, document.root()).into_iter().find(|node| {
                    matches!(
                        document.node(*node).map(nav_dom::Node::data),
                        Some(NodeData::Element(element))
                            if element.namespace() == HTML_NAMESPACE && element.name() == "title"
                    )
                });
                let text = match title.map(|title| text_content(&document, title)) {
                    Some(HostValue::String(text)) => text,
                    _ => Arc::from(""),
                };
                // Whitespace stripped and collapsed.
                let collapsed: Vec<&str> = text
                    .split([' ', '\t', '\n', '\u{c}', '\r'])
                    .filter(|part| !part.is_empty())
                    .collect();
                Ok(string(collapsed.join(" ")))
            }
            ("getElementById", Access::Call) => {
                need(1)?;
                let id = cx.to_string(&arg(0))?;
                let document = self.document.borrow();
                let found = descendants(&document, document.root())
                    .into_iter()
                    .find(|candidate| element_attribute(&document, *candidate, "id") == Some(&*id));
                Ok(wrap(&document, found))
            }
            ("createElement", Access::Call) => {
                need(1)?;
                let name = cx.to_string(&arg(0))?;
                let valid = name
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_ascii_alphabetic())
                    && name
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == '-');
                if !valid {
                    return Err(unsupported(
                        "`createElement` with this name throws a DOMException or needs a custom element, which is not supported yet",
                    ));
                }
                let mut document = self.document.borrow_mut();
                let element = document.create_element(name.to_ascii_lowercase(), []);
                Ok(wrap(&document, Some(element)))
            }
            ("createElementNS", Access::Call) => {
                need(2)?;
                // `DOMString?`: `undefined` is `null`, and so is `""`.
                let namespace = match arg(0) {
                    HostValue::Undefined | HostValue::Null => Arc::from(""),
                    other => cx.to_string(&other)?,
                };
                let name = cx.to_string(&arg(1))?;
                if !matches!(arg(2), HostValue::Undefined) {
                    return Err(unsupported(
                        "the options of `createElementNS` are for custom elements, which are not supported yet",
                    ));
                }
                if name.contains(':') {
                    return Err(unsupported(
                        "`createElementNS` with a prefix is not supported yet",
                    ));
                }
                if !plain_name(&name) {
                    return Err(unsupported(
                        "`createElementNS` with this name throws a DOMException, or takes a name the engine does not check yet, which is not supported yet",
                    ));
                }
                if &*name == "xmlns" || &*namespace == XMLNS_NAMESPACE {
                    return Err(unsupported(
                        "`createElementNS` with `xmlns` throws a DOMException, or makes an element in the XMLNS namespace, which is not supported yet",
                    ));
                }
                if &*namespace != HTML_NAMESPACE && read_by_name(&name) {
                    return Err(unsupported(format!(
                        "an element `{name}` outside HTML is not supported yet: the engine takes it for the HTML one"
                    )));
                }
                if &*namespace == HTML_NAMESPACE && name.bytes().any(|b| b.is_ascii_uppercase()) {
                    return Err(unsupported(
                        "an HTML element with uppercase in its local name is not supported yet",
                    ));
                }
                let mut document = self.document.borrow_mut();
                let element = document.create_element_in_namespace(&*namespace, &*name, []);
                Ok(wrap(&document, Some(element)))
            }
            ("createEvent", Access::Call) => {
                need(1)?;
                let name = cx.to_string(&arg(0))?;
                let Some(class) = event_interface(&name) else {
                    return Err(unsupported(format!(
                        "`createEvent('{name}')` makes an event interface the engine does not have, or throws a DOMException, which is not supported yet"
                    )));
                };
                let (_, handle) = self.make_event(cx, class, "", false, false, false, false)?;
                Ok(HostValue::Script(handle))
            }
            ("namespaceURI" | "localName", Access::Get) => {
                let document = self.document.borrow();
                Ok(match document.node(node).map(nav_dom::Node::data) {
                    Some(NodeData::Element(element)) if member.name == "localName" => {
                        string(element.name())
                    }
                    Some(NodeData::Element(element)) if !element.namespace().is_empty() => {
                        string(element.namespace())
                    }
                    _ => HostValue::Null,
                })
            }
            // Elements are made without a prefix: by the parser, which
            // gives none, and by `createElementNS`, which refuses one.
            ("prefix", Access::Get) => Ok(HostValue::Null),
            ("createTextNode" | "createComment", Access::Call) => {
                need(1)?;
                let text = cx.to_string(&arg(0))?;
                let mut document = self.document.borrow_mut();
                let created = if member.name == "createTextNode" {
                    document.create_text(&*text)
                } else {
                    document.create_comment(&*text)
                };
                Ok(wrap(&document, Some(created)))
            }
            ("querySelector", Access::Call) => {
                need(1)?;
                let (list, reach) = selector(cx, &arg(0))?;
                let document = self.document.borrow();
                let outside = outside_selectors(&document, node, reach);
                for candidate in descendants(&document, node) {
                    if !is_element(&document, candidate) {
                        continue;
                    }
                    if outside.contains(&candidate) {
                        return Err(refuse_foreign_selector());
                    }
                    if list.matches(&document, candidate) {
                        return Ok(wrap(&document, Some(candidate)));
                    }
                }
                Ok(HostValue::Null)
            }

            // Element.
            ("id" | "className", Access::Get) => {
                let name = if member.name == "id" { "id" } else { "class" };
                let document = self.document.borrow();
                Ok(string(
                    element_attribute(&document, node, name).unwrap_or(""),
                ))
            }
            ("id" | "className", Access::Set) => {
                let name = if member.name == "id" { "id" } else { "class" };
                let value = cx.to_string(&arg(0))?;
                self.document
                    .borrow_mut()
                    .set_attribute(node, name, &value)
                    .map_err(tree_error)?;
                Ok(HostValue::Undefined)
            }
            ("getAttribute" | "hasAttribute", Access::Call) => {
                need(1)?;
                let name = cx.to_string(&arg(0))?;
                let document = self.document.borrow();
                let name = if is_html_element(&document, node) {
                    name.to_ascii_lowercase()
                } else {
                    name.to_string()
                };
                let value = element_attribute(&document, node, &name);
                Ok(if member.name == "hasAttribute" {
                    HostValue::Boolean(value.is_some())
                } else {
                    value.map_or(HostValue::Null, string)
                })
            }
            ("setAttribute", Access::Call) => {
                need(2)?;
                let name = cx.to_string(&arg(0))?;
                // `(TrustedType or DOMString)`: a trusted value gives its own
                // string, whatever its `toString` says.
                let value = match self.trusted_data(cx, &arg(1), trusted::ANY) {
                    Some(data) => data,
                    None => cx.to_string(&arg(1))?,
                };
                let name = attribute_name(&self.document.borrow(), node, &name, "setAttribute")?;
                self.check_attribute_sink(cx, node, &name, &arg(1))?;
                self.document
                    .borrow_mut()
                    .set_attribute(node, &name, &value)
                    .map_err(tree_error)?;
                Ok(HostValue::Undefined)
            }
            ("removeAttribute", Access::Call) => {
                need(1)?;
                let name = cx.to_string(&arg(0))?;
                let mut document = self.document.borrow_mut();
                let name = if is_html_element(&document, node) {
                    name.to_ascii_lowercase()
                } else {
                    name.to_string()
                };
                document.remove_attribute(node, &name).map_err(tree_error)?;
                Ok(HostValue::Undefined)
            }
            ("title", Access::Set) => Err(unsupported("setting `title` is not supported yet")),
            ("innerHTML", Access::Set) => {
                // `(TrustedHTML or [LegacyNullToEmptyString] DOMString)`:
                // a `TrustedHTML` gives its own string; the other trusted
                // values are strings like any object.
                let text = match self.trusted_data(cx, &arg(0), &[TRUSTED_HTML]) {
                    Some(data) => data,
                    None => match arg(0) {
                        HostValue::Null => Arc::from(""),
                        other => cx.to_string(&other)?,
                    },
                };
                self.check_sink(cx, &arg(0), TRUSTED_HTML, "setting `innerHTML`")?;
                let context = {
                    let document = self.document.borrow();
                    match document.node(node).map(nav_dom::Node::data) {
                        Some(NodeData::Element(element))
                            if element.namespace() == HTML_NAMESPACE =>
                        {
                            element.name().to_owned()
                        }
                        _ => {
                            return Err(unsupported(
                                "setting `innerHTML` of an element outside HTML is not supported yet",
                            ));
                        }
                    }
                };
                let fragment = nav_html::parse_fragment(
                    &text,
                    &context,
                    nav_html::ParseOptions::default().scripting_enabled(true),
                )
                .into_document();
                let Some(root) = document_element(&fragment) else {
                    return Ok(HostValue::Undefined);
                };
                let mut document = self.document.borrow_mut();
                let children: Vec<NodeId> = document.children(node).collect();
                for child in children {
                    document.detach(child).map_err(tree_error)?;
                }
                for child in fragment.children(root) {
                    let copy = document.import(&fragment, child).map_err(tree_error)?;
                    document.append_child(node, copy).map_err(tree_error)?;
                }
                Ok(HostValue::Undefined)
            }
            ("innerHTML", Access::Get) => Ok(string(nav_dom::serialize_children(
                &self.document.borrow(),
                node,
            ))),
            ("firstElementChild" | "lastElementChild", Access::Get) => {
                let document = self.document.borrow();
                let mut children = document
                    .children(node)
                    .filter(|child| is_element(&document, *child));
                let found = if member.name == "firstElementChild" {
                    children.next()
                } else {
                    children.last()
                };
                Ok(wrap(&document, found))
            }
            ("previousElementSibling" | "nextElementSibling", Access::Get) => {
                let document = self.document.borrow();
                let mut current = Some(node);
                loop {
                    current = current
                        .and_then(|current| document.node(current))
                        .and_then(|data| {
                            if member.name == "previousElementSibling" {
                                data.previous_sibling()
                            } else {
                                data.next_sibling()
                            }
                        });
                    match current {
                        Some(candidate) if is_element(&document, candidate) => {
                            return Ok(wrap(&document, Some(candidate)));
                        }
                        Some(_) => {}
                        None => return Ok(HostValue::Null),
                    }
                }
            }
            ("childElementCount", Access::Get) => {
                let document = self.document.borrow();
                let count = document
                    .children(node)
                    .filter(|child| is_element(&document, *child))
                    .count();
                Ok(HostValue::Number(count as f64))
            }
            ("matches" | "closest", Access::Call) => {
                need(1)?;
                let (list, reach) = selector(cx, &arg(0))?;
                let document = self.document.borrow();
                let outside = outside_selectors(&document, node, reach);
                if member.name == "matches" {
                    if outside.contains(&node) {
                        return Err(refuse_foreign_selector());
                    }
                    return Ok(HostValue::Boolean(list.matches(&document, node)));
                }
                let mut current = Some(node);
                while let Some(candidate) =
                    current.filter(|candidate| is_element(&document, *candidate))
                {
                    if outside.contains(&candidate) {
                        return Err(refuse_foreign_selector());
                    }
                    if list.matches(&document, candidate) {
                        return Ok(wrap(&document, Some(candidate)));
                    }
                    current = parent(&document, candidate);
                }
                Ok(HostValue::Null)
            }

            // CharacterData and DocumentType.
            ("data", Access::Get) => Ok(text_content(&self.document.borrow(), node)),
            ("data", Access::Set) => {
                let text = match arg(0) {
                    HostValue::Null => Arc::from(""),
                    other => cx.to_string(&other)?,
                };
                self.document
                    .borrow_mut()
                    .set_character_data(node, &text)
                    .map_err(tree_error)?;
                Ok(HostValue::Undefined)
            }
            ("length", Access::Get) => match text_content(&self.document.borrow(), node) {
                HostValue::String(text) => {
                    Ok(HostValue::Number(text.encode_utf16().count() as f64))
                }
                _ => Ok(HostValue::Number(0.0)),
            },
            ("name", Access::Get) => {
                let document = self.document.borrow();
                Ok(string(match document.node(node).map(nav_dom::Node::data) {
                    Some(NodeData::Doctype(doctype)) => doctype.name(),
                    _ => "",
                }))
            }
            (name, _) => Err(unsupported(format!(
                "`{name}` of the DOM is not supported yet"
            ))),
        }
    }
}

fn tree_error(error: nav_dom::TreeError) -> Error {
    unsupported(format!("a DOM change failed: {error}"))
}
