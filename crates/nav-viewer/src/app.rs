// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The browser window: navigation, history, input and frame composition.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use nav_browser::{Browser, ScriptedPage};
use nav_engine::{
    Canvas, FormSubmission, InteractionState, LayoutTree, Method, NodeId, Page, Rect,
    ScrollSnapType, ScrollableArea, Scrollbar, TextEngine, Url, file_url, horizontal_scrollbar,
    parse_address, vertical_scrollbar,
};
use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorIcon, Window, WindowId};

use crate::address_bar::AddressBar;
use crate::chrome::{
    Chrome, ChromeLayout, ChromeState, ChromeTarget, FrameParts, compose_frame, render_status,
};
use crate::history::History;
use crate::pages::{START_URL, error_page, start_page};

/// Pixels scrolled per wheel notch or arrow key, in CSS pixels.
const LINE_SCROLL: f32 = 40.0;
/// Zoom steps offered by Ctrl+plus and Ctrl+minus, relative to 100 %.
const ZOOM_LEVELS: &[f32] = &[
    0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0,
];
/// How long a transient status message stays visible.
const STATUS_DURATION: Duration = Duration::from_secs(3);
/// Two clicks closer than this select a word in the address bar.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Messages sent to the event loop by loading threads.
pub enum UserEvent {
    Loaded {
        id: u64,
        request: Request,
        outcome: Result<ScriptedPage, String>,
    },
}

/// What a navigation loads: an URL, or the result of a form submission.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Url(Url),
    Form(FormSubmission),
}

impl Target {
    /// The document URL shown in the address bar and used for history.
    fn url(&self) -> &Url {
        match self {
            Self::Url(url) => url,
            Self::Form(submission) => &submission.url,
        }
    }

    /// The request a loading thread sends to the browser.
    fn into_request(self) -> nav_engine::Request {
        match self {
            Self::Url(url) => nav_engine::Request::get(url),
            Self::Form(submission) if submission.method == Method::Get => {
                nav_engine::Request::get(submission.url)
            }
            Self::Form(submission) => nav_engine::Request::post(
                submission.url,
                submission.content_type.unwrap_or_default(),
                submission.body,
            ),
        }
    }
}

/// A navigation in progress.
#[derive(Clone, Debug)]
pub struct Request {
    target: Target,
    kind: NavigationKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NavigationKind {
    /// A new history entry (typed address, link).
    Push,
    /// The current entry again, keeping the scroll position.
    Reload,
    /// An existing history entry (back, forward).
    Traverse(usize),
}

struct Loading {
    id: u64,
    started: Instant,
}

/// The scrollbar currently being dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScrollTarget {
    Page,
    Area(NodeId),
}

/// A scrollbar drag, in device pixels of the page canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ScrollDrag {
    target: ScrollTarget,
    start: (f32, f32),
    start_scroll: f32,
    max_scroll: f32,
    track_length: f32,
    thumb_length: f32,
}

/// Maps mouse movement along a scrollbar track to a new scroll offset.
fn drag_scroll(
    origin: f32,
    delta: f32,
    max_scroll: f32,
    track_length: f32,
    thumb_length: f32,
) -> f32 {
    let usable = (track_length - thumb_length).max(1.0);
    (origin + delta * max_scroll / usable).clamp(0.0, max_scroll)
}

/// Everything that decides how the page canvas looks; the canvas is reused
/// while it does not change, so typing in the address bar or hovering the
/// toolbar does not repaint the page.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PaintKey {
    generation: u64,
    size: (u32, u32),
    zoom: f32,
    scroll_y: f32,
    scroll_x_version: u64,
}

pub struct ViewerApp {
    browser: Browser,
    proxy: EventLoopProxy<UserEvent>,
    initial_size: (u32, u32),
    start_url: Option<Url>,
    focus_address_on_start: bool,

    page: ScriptedPage,
    /// Wall clock the page's realm clock was last advanced to.
    script_clock: Instant,
    /// How much of `page.console()` and `page.errors()` was already reported.
    reported_console: usize,
    reported_errors: usize,
    reported_runtime_errors: usize,
    /// Whether to print the page's console lines and every script error, or
    /// only summarize them.
    script_log: bool,
    history: History,
    loading: Option<Loading>,
    next_load_id: u64,

    /// Device pixels per CSS pixel.
    zoom: f32,
    /// The zoom that means "100 %": the window scale factor.
    base_zoom: f32,
    layout: Option<LayoutTree>,
    layout_key: ((u32, u32), f32),
    /// Page scroll offsets, in CSS pixels.
    scroll_y: f32,
    scroll_x: HashMap<NodeId, f32>,
    scroll_x_version: u64,
    pending_scroll: Option<f32>,
    pending_fragment: Option<String>,
    generation: u64,
    page_canvas: Option<(PaintKey, Canvas)>,

    chrome: Chrome,
    /// Text engine for the toolbar and status bubble.
    ui_text: Arc<TextEngine>,
    address: AddressBar,
    /// Focused text-like form control and the editor holding its value.
    focused_control: Option<NodeId>,
    form_field: AddressBar,
    /// Element currently under the pointer for CSS `:hover`.
    hovered_node: Option<NodeId>,
    /// Element currently pressed for CSS `:active`.
    active_node: Option<NodeId>,
    chrome_hover: Option<ChromeTarget>,
    chrome_pressed: Option<ChromeTarget>,
    selecting_text: bool,
    last_address_click: Option<Instant>,

    cursor: (f32, f32),
    modifiers: ModifiersState,
    scroll_drag: Option<ScrollDrag>,
    hovered_link: Option<Url>,
    pressed_link: Option<Target>,
    pressed_checkable: Option<NodeId>,
    cursor_icon: CursorIcon,
    status: Option<(String, Instant)>,

    window: Option<Rc<Window>>,
    context: Option<Context<Rc<Window>>>,
    surface: Option<Surface<Rc<Window>, Rc<Window>>>,
    clipboard: Option<arboard::Clipboard>,
}

impl ViewerApp {
    pub fn new(
        start_url: Url,
        proxy: EventLoopProxy<UserEvent>,
        width: u32,
        height: u32,
        focus_address: bool,
        scripting: bool,
        script_log: bool,
    ) -> Self {
        let browser = Browser::new().scripting(scripting);
        let blank = Url::parse("about:blank").expect("about:blank is a valid URL");
        let page = browser
            .load_html(blank, "")
            .expect("an in-memory blank page cannot fail to load");
        let ui_text = Arc::new(page.page().text_engine().clone());
        let chrome = Chrome::new(Arc::clone(&ui_text));
        Self {
            browser,
            proxy,
            initial_size: (width, height),
            start_url: Some(start_url),
            focus_address_on_start: focus_address,
            page,
            script_clock: Instant::now(),
            reported_console: 0,
            reported_errors: 0,
            reported_runtime_errors: 0,
            script_log,
            history: History::default(),
            loading: None,
            next_load_id: 0,
            zoom: 1.0,
            base_zoom: 1.0,
            layout: None,
            layout_key: ((0, 0), 0.0),
            scroll_y: 0.0,
            scroll_x: HashMap::new(),
            scroll_x_version: 0,
            pending_scroll: None,
            pending_fragment: None,
            generation: 0,
            page_canvas: None,
            chrome,
            ui_text,
            address: AddressBar::default(),
            focused_control: None,
            form_field: AddressBar::default(),
            hovered_node: None,
            active_node: None,
            chrome_hover: None,
            chrome_pressed: None,
            selecting_text: false,
            last_address_click: None,
            cursor: (0.0, 0.0),
            modifiers: ModifiersState::empty(),
            scroll_drag: None,
            hovered_link: None,
            pressed_link: None,
            pressed_checkable: None,
            cursor_icon: CursorIcon::Default,
            status: None,
            window: None,
            context: None,
            surface: None,
            clipboard: None,
        }
    }

    fn request_redraw(&self) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// The engine page the scripts last left.
    fn page(&self) -> &Page {
        self.page.page()
    }

    fn scale(&self) -> f32 {
        self.window
            .as_ref()
            .map_or(1.0, |window| window.scale_factor() as f32)
    }

    fn chrome_layout(&self) -> ChromeLayout {
        let width = self
            .window
            .as_ref()
            .map_or(self.initial_size.0, |window| window.inner_size().width);
        ChromeLayout::new(width, self.scale())
    }

    /// The page viewport in device pixels.
    fn viewport(&self) -> (u32, u32) {
        let Some(window) = &self.window else {
            return (0, 0);
        };
        let size = window.inner_size();
        let chrome = self.chrome_layout().height;
        (size.width, size.height.saturating_sub(chrome))
    }

    /// Converts the cursor to page canvas device pixels, if it is over the
    /// page.
    fn page_point(&self) -> Option<(f32, f32)> {
        let chrome = self.chrome_layout().height as f32;
        let (width, height) = self.viewport();
        let (x, y) = (self.cursor.0, self.cursor.1 - chrome);
        (x >= 0.0 && y >= 0.0 && x < width as f32 && y < height as f32).then_some((x, y))
    }

    /// Converts the cursor to document coordinates in CSS pixels.
    fn document_point(&self) -> Option<(f32, f32)> {
        let (x, y) = self.page_point()?;
        Some((x / self.zoom, y / self.zoom + self.scroll_y))
    }

    /// Scroll information used to shift `position: sticky` boxes when
    /// painting and hit-testing, in CSS pixels.
    fn sticky_scroll(&self) -> Option<(f32, f32)> {
        Some((self.scroll_y, self.viewport().1 as f32 / self.zoom))
    }

    fn max_scroll_y(&self) -> f32 {
        let viewport = self.viewport().1 as f32 / self.zoom;
        self.layout
            .as_ref()
            .map_or(0.0, |layout| (layout.content_height() - viewport).max(0.0))
    }

    fn set_scroll_y(&mut self, scroll_y: f32) {
        let max = self.max_scroll_y();
        // When layout is missing (e.g. invalidated by a hover/style change
        // during scroll), keep the requested offset and let ensure_layout()
        // clamp it once layout is rebuilt.
        let clamped = if self.layout.is_some() {
            scroll_y.clamp(0.0, max)
        } else {
            scroll_y.max(0.0)
        };
        if clamped != self.scroll_y {
            self.scroll_y = clamped;
            self.request_redraw();
        }
    }

    fn set_area_scroll(&mut self, node: NodeId, offset: f32) {
        self.scroll_x.insert(node, offset);
        self.scroll_x_version += 1;
        self.request_redraw();
    }

    // ----- navigation -------------------------------------------------

    fn navigate(&mut self, url: Url, kind: NavigationKind) {
        self.navigate_target(Target::Url(url), kind);
    }

    /// Navigates to the result of a submitted form.
    fn navigate_form(&mut self, submission: FormSubmission) {
        self.navigate_target(Target::Form(submission), NavigationKind::Push);
    }

    fn navigate_target(&mut self, target: Target, kind: NavigationKind) {
        // Commit a field the person was typing before leaving the page.
        self.blur_form_field();
        let url = target.url();
        if !matches!(url.scheme(), "http" | "https" | "file" | "data" | "about") {
            self.show_status(format!("Liens « {}: » non pris en charge", url.scheme()));
            return;
        }

        // Fragment-only changes scroll within the current document. A form
        // always goes through the network, even when its action names this
        // same document.
        if matches!(target, Target::Url(_))
            && same_document(self.page().url(), url)
            && self.loading.is_none()
        {
            match kind {
                NavigationKind::Push if url.fragment().is_some() => {
                    self.history.save_scroll(self.scroll_y);
                    self.history.push(url.clone());
                    self.scroll_to_fragment(url.fragment().unwrap_or_default());
                    self.show_url(url);
                    return;
                }
                NavigationKind::Traverse(index) => {
                    self.history.save_scroll(self.scroll_y);
                    self.history.go_to(index);
                    if let Some(entry) = self.history.current().cloned() {
                        self.set_scroll_y(entry.scroll_y);
                        self.show_url(&entry.url);
                    }
                    return;
                }
                _ => {}
            }
        }

        let request = Request { target, kind };
        if request.target.url().as_str() == START_URL {
            let page = self
                .browser
                .load_html(request.target.url().clone(), start_page())
                .expect("the start page cannot fail to load");
            self.finish_load(request, Ok(page));
            return;
        }

        self.next_load_id += 1;
        let id = self.next_load_id;
        self.loading = Some(Loading {
            id,
            started: Instant::now(),
        });
        if !self.address.is_focused() {
            self.address.set_text(address_text(request.target.url()));
        }
        let browser = self.browser.clone();
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            let outcome = browser
                .load_request(&request.target.clone().into_request())
                .map_err(|error| error.to_string());
            // The window may be gone; nothing to do then.
            let _ = proxy.send_event(UserEvent::Loaded {
                id,
                request,
                outcome,
            });
        });
        self.request_redraw();
    }

    fn finish_load(&mut self, request: Request, outcome: Result<ScriptedPage, String>) {
        self.loading = None;
        let page = outcome.unwrap_or_else(|reason| {
            eprintln!("nav-viewer: {reason}");
            let failed = request.target.url();
            self.browser
                .load_html(failed.clone(), error_page(failed.as_str(), &reason))
                .expect("an in-memory error page cannot fail to load")
        });
        let url = page.page().url().clone();

        // Keep the request's method and body, but the URL after redirects.
        let submission = match &request.target {
            Target::Form(form) => {
                let mut form = form.clone();
                form.url = url.clone();
                Some(form)
            }
            Target::Url(_) => None,
        };
        let same_page = self.history.current().is_some_and(|entry| entry.url == url);
        self.history.save_scroll(self.scroll_y);
        let restore = match request.kind {
            NavigationKind::Push => {
                // Following a link to the page already shown replaces it.
                match submission {
                    Some(form) if same_page => self.history.replace_submission(form),
                    Some(form) => self.history.push_submission(form),
                    None if same_page => self.history.replace_url(url.clone()),
                    None => self.history.push(url.clone()),
                }
                None
            }
            NavigationKind::Reload => {
                match submission {
                    Some(form) => self.history.replace_submission(form),
                    None => self.history.replace_url(url.clone()),
                }
                Some(self.scroll_y)
            }
            NavigationKind::Traverse(index) => {
                self.history.go_to(index);
                match submission {
                    Some(form) => self.history.replace_submission(form),
                    None => self.history.replace_url(url.clone()),
                }
                self.history.current().map(|entry| entry.scroll_y)
            }
        };

        self.page = page;
        self.script_clock = Instant::now();
        self.reported_console = 0;
        self.reported_errors = 0;
        self.reported_runtime_errors = 0;
        self.generation += 1;
        self.layout = None;
        self.page_canvas = None;
        self.scroll_y = 0.0;
        self.scroll_x.clear();
        self.scroll_x_version += 1;
        self.scroll_drag = None;
        self.hovered_link = None;
        self.pressed_link = None;
        self.focused_control = None;
        self.form_field.blur();
        self.hovered_node = None;
        self.active_node = None;
        self.pending_scroll = restore;
        self.pending_fragment = if restore.is_none() {
            url.fragment().map(str::to_owned)
        } else {
            None
        };
        self.show_url(&url);
        self.update_title();
        self.update_hover();
        self.report_scripts(true);
        self.request_redraw();
    }

    /// Prints what the scripts printed or failed to do since the last call,
    /// to the terminal when `script_log` is set, and summarizes it in the
    /// status bubble when `summarize` is set (on load).
    fn report_scripts(&mut self, summarize: bool) {
        let console = self.page.console();
        if self.script_log {
            for line in &console[self.reported_console..] {
                eprintln!("nav-viewer: console: {line}");
            }
        }
        self.reported_console = console.len();

        let errors = self.page.errors();
        if self.script_log {
            for error in &errors[self.reported_errors..] {
                match &error.url {
                    Some(url) => eprintln!(
                        "nav-viewer: script {} ({url}): {}",
                        error.index, error.message
                    ),
                    None => eprintln!("nav-viewer: script {}: {}", error.index, error.message),
                }
            }
        }
        self.reported_errors = errors.len();

        let runtime = self.page.runtime_errors();
        if self.script_log {
            for error in &runtime[self.reported_runtime_errors..] {
                eprintln!("nav-viewer: script: {error}");
            }
        }
        self.reported_runtime_errors = runtime.len();

        if summarize && self.page.script_count() > 0 {
            let failed = errors.len() + runtime.len();
            let message = match (failed, self.script_log) {
                (0, _) => format!("{} script(s) exécuté(s)", self.page.script_count()),
                (failed, false) => format!(
                    "{} script(s), {failed} en erreur (--script-log)",
                    self.page.script_count()
                ),
                (failed, true) => {
                    format!("{} script(s), {failed} en erreur", self.page.script_count())
                }
            };
            self.show_status(message);
        }
    }

    /// Builds the layout and the page canvas again after a script changed
    /// the document.
    fn invalidate_page(&mut self) {
        self.layout = None;
        self.page_canvas = None;
        self.generation += 1;
        self.request_redraw();
    }

    /// Moves the page's clock to the wall clock and runs the timers due by
    /// then. The layout is rebuilt when one fired.
    fn run_timers(&mut self) {
        if !self.page.has_scripts() {
            return;
        }
        let elapsed = self.script_clock.elapsed();
        self.script_clock = Instant::now();
        if self.page.advance(elapsed.as_secs_f64() * 1000.0) {
            self.invalidate_page();
            self.update_hover();
        }
        // A timer may print without changing the document; its output still
        // belongs on the terminal.
        self.report_scripts(false);
    }

    /// Dispatches a click at the node under the pointer, if the page has
    /// scripts, then rebuilds the page if the handler changed it.
    fn click_page_at_cursor(&mut self) {
        if !self.page.has_scripts() {
            return;
        }
        let Some((x, y)) = self.document_point() else {
            return;
        };
        let node = self.layout.as_ref().and_then(|layout| {
            layout.hit_test_at_scroll(x, y, &self.scroll_x, self.sticky_scroll())
        });
        let Some(node) = node else {
            return;
        };
        if self.page.click_node(node) {
            self.invalidate_page();
            self.update_hover();
        }
        // A handler may print without changing the document.
        self.report_scripts(false);
    }

    fn show_url(&mut self, url: &Url) {
        if !self.address.is_focused() {
            self.address.set_text(address_text(url));
        }
        self.request_redraw();
    }

    fn update_title(&self) {
        let Some(window) = &self.window else {
            return;
        };
        let name = self.page().title().unwrap_or_else(|| {
            let url = self.page().url();
            match url.scheme() {
                "file" => url
                    .path_segments()
                    .and_then(|mut segments| segments.next_back().map(str::to_owned))
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| url.to_string()),
                "http" | "https" => url.host_str().unwrap_or_default().to_owned(),
                _ => url.to_string(),
            }
        });
        let title = if name.is_empty() {
            "Nav".to_owned()
        } else {
            format!("{name} — Nav")
        };
        window.set_title(&title);
    }

    fn go(&mut self, delta: isize) {
        if let Some(index) = self.history.offset(delta)
            && let Some(entry) = self.history.get(index)
        {
            // Replaying a POST history entry sends its body again.
            let target = match &entry.submission {
                Some(form) => Target::Form(form.clone()),
                None => Target::Url(entry.url.clone()),
            };
            self.navigate_target(target, NavigationKind::Traverse(index));
        }
    }

    fn reload(&mut self) {
        let submission = self
            .history
            .current()
            .and_then(|entry| entry.submission.clone());
        match submission {
            Some(form) => self.navigate_target(Target::Form(form), NavigationKind::Reload),
            None => {
                let url = self.page().url().clone();
                self.navigate(url, NavigationKind::Reload);
            }
        }
    }

    fn stop(&mut self) {
        if self.loading.take().is_some() {
            let url = self.page().url().clone();
            self.show_url(&url);
            self.request_redraw();
        }
    }

    fn submit_address(&mut self) {
        let current_dir = std::env::current_dir().ok();
        match parse_address(self.address.text(), current_dir.as_deref()) {
            Ok(url) => {
                self.address.blur();
                self.navigate(url, NavigationKind::Push);
            }
            Err(error) => self.show_status(error.to_string()),
        }
    }

    fn scroll_to_fragment(&mut self, fragment: &str) {
        let offset = self
            .layout
            .as_ref()
            .and_then(|layout| self.page().fragment_offset(layout, fragment));
        match offset {
            Some(offset) => self.set_scroll_y(offset),
            None if self.layout.is_none() => self.pending_fragment = Some(fragment.to_owned()),
            None => {}
        }
    }

    fn show_status(&mut self, message: String) {
        self.status = Some((message, Instant::now() + STATUS_DURATION));
        self.request_redraw();
    }

    // ----- zoom -------------------------------------------------------

    fn set_zoom(&mut self, zoom: f32) {
        let zoom = zoom.clamp(0.25 * self.base_zoom, 5.0 * self.base_zoom);
        if (zoom - self.zoom).abs() > f32::EPSILON {
            self.zoom = zoom;
            self.layout = None;
            self.show_status(format!(
                "Zoom : {} %",
                (zoom / self.base_zoom * 100.0).round()
            ));
        }
    }

    fn step_zoom(&mut self, direction: i32) {
        let relative = self.zoom / self.base_zoom;
        let next = if direction > 0 {
            ZOOM_LEVELS
                .iter()
                .copied()
                .find(|level| *level > relative + 0.001)
        } else {
            ZOOM_LEVELS
                .iter()
                .rev()
                .copied()
                .find(|level| *level < relative - 0.001)
        };
        if let Some(level) = next {
            self.set_zoom(level * self.base_zoom);
        }
    }

    // ----- scrollbars ---------------------------------------------------

    fn page_scrollbar(&self) -> Option<Scrollbar> {
        let layout = self.layout.as_ref()?;
        let (width, height) = self.viewport();
        vertical_scrollbar(
            width as f32,
            height as f32,
            layout.content_height() * self.zoom,
            self.scroll_y * self.zoom,
        )
    }

    fn area_scrollbar(&self, area: &ScrollableArea) -> Option<Scrollbar> {
        let offset = self.scroll_x.get(&area.node).copied().unwrap_or(0.0);
        let rect = Rect {
            x: area.rect.x * self.zoom,
            y: (area.rect.y - self.scroll_y) * self.zoom,
            width: area.rect.width * self.zoom,
            height: area.rect.height * self.zoom,
        };
        horizontal_scrollbar(rect, area.max_scroll_x * self.zoom, offset * self.zoom)
    }

    /// Starts dragging a scrollbar or pages towards a click on its track.
    /// Returns whether the click hit a scrollbar.
    fn begin_scroll(&mut self, x: f32, y: f32) -> bool {
        let Some(layout) = self.layout.as_ref() else {
            return false;
        };
        let areas = layout.scrollable_areas();
        let page = self.page_scrollbar();
        let area_bars: Vec<_> = areas
            .into_iter()
            .filter_map(|area| self.area_scrollbar(&area).map(|bar| (area, bar)))
            .collect();

        // Container bars are painted after the page bar, so they win overlaps.
        for (area, bar) in &area_bars {
            if !bar.track.contains(x, y) {
                continue;
            }
            let offset = self.scroll_x.get(&area.node).copied().unwrap_or(0.0);
            if bar.thumb.contains(x, y) {
                self.scroll_drag = Some(ScrollDrag {
                    target: ScrollTarget::Area(area.node),
                    start: (x, y),
                    start_scroll: offset * self.zoom,
                    max_scroll: area.max_scroll_x * self.zoom,
                    track_length: bar.track.width,
                    thumb_length: bar.thumb.width,
                });
            } else {
                let step = if x < bar.thumb.x {
                    -area.rect.width
                } else {
                    area.rect.width
                };
                self.set_area_scroll(area.node, (offset + step).clamp(0.0, area.max_scroll_x));
            }
            return true;
        }

        let Some(bar) = page else {
            return false;
        };
        if !bar.track.contains(x, y) {
            return false;
        }
        if bar.thumb.contains(x, y) {
            self.scroll_drag = Some(ScrollDrag {
                target: ScrollTarget::Page,
                start: (x, y),
                start_scroll: self.scroll_y * self.zoom,
                max_scroll: self.max_scroll_y() * self.zoom,
                track_length: bar.track.height,
                thumb_length: bar.thumb.height,
            });
        } else {
            let page = self.viewport().1 as f32 / self.zoom;
            let step = if y < bar.thumb.y { -page } else { page };
            self.set_scroll_y(self.scroll_y + step);
        }
        true
    }

    fn update_scroll_drag(&mut self) {
        let (Some(drag), Some((x, y))) = (self.scroll_drag, self.page_point_unclamped()) else {
            return;
        };
        let delta = match drag.target {
            ScrollTarget::Page => y - drag.start.1,
            ScrollTarget::Area(_) => x - drag.start.0,
        };
        let next = drag_scroll(
            drag.start_scroll,
            delta,
            drag.max_scroll,
            drag.track_length,
            drag.thumb_length,
        ) / self.zoom;
        match drag.target {
            ScrollTarget::Page => self.set_scroll_y(next),
            ScrollTarget::Area(node) => self.set_area_scroll(node, next),
        }
    }

    /// The cursor in page canvas coordinates, even outside the page, so a
    /// scrollbar drag keeps following the pointer.
    fn page_point_unclamped(&self) -> Option<(f32, f32)> {
        self.window.as_ref()?;
        let chrome = self.chrome_layout().height as f32;
        Some((self.cursor.0, self.cursor.1 - chrome))
    }

    fn scroll_horizontally(&mut self, delta: f32) -> bool {
        let Some((x, y)) = self.document_point() else {
            return false;
        };
        let area = self
            .layout
            .as_ref()
            .map(LayoutTree::scrollable_areas)
            .unwrap_or_default()
            .into_iter()
            .filter(|area| area.rect.contains(x, y) && area.max_scroll_x > 0.0)
            .min_by(|a, b| {
                (a.rect.width * a.rect.height).total_cmp(&(b.rect.width * b.rect.height))
            });
        let Some(area) = area else {
            return false;
        };
        let offset = self.scroll_x.get(&area.node).copied().unwrap_or(0.0);
        let next = (offset + delta).clamp(0.0, area.max_scroll_x);
        let snapped = match area.snap_type {
            ScrollSnapType::XMandatory => {
                let directional = area.snap_points.iter().copied().filter(|point| {
                    if delta > 0.0 {
                        *point > offset + 0.5
                    } else {
                        *point < offset - 0.5
                    }
                });
                if delta > 0.0 {
                    directional.min_by(f32::total_cmp).unwrap_or(next)
                } else {
                    directional.max_by(f32::total_cmp).unwrap_or(next)
                }
            }
            ScrollSnapType::XProximity => area
                .snap_points
                .iter()
                .copied()
                .min_by(|a, b| (a - next).abs().total_cmp(&(b - next).abs()))
                .filter(|snap| (snap - next).abs() <= 24.0)
                .unwrap_or(next),
            _ => next,
        };
        self.set_area_scroll(area.node, snapped);
        true
    }

    // ----- pointer ------------------------------------------------------

    fn link_under_cursor(&self) -> Option<Target> {
        let layout = self.layout.as_ref()?;
        let (x, y) = self.document_point()?;
        if let Some(url) =
            self.page()
                .link_at_with_scroll(layout, x, y, &self.scroll_x, self.sticky_scroll())
        {
            return Some(Target::Url(url));
        }
        self.page()
            .form_submission_at_with_scroll(layout, x, y, &self.scroll_x, self.sticky_scroll())
            .map(Target::Form)
    }

    /// Returns the editable form control under the pointer, if any.
    fn control_under_cursor(&self) -> Option<NodeId> {
        let layout = self.layout.as_ref()?;
        let (x, y) = self.document_point()?;
        let mut node = layout.hit_test_at_scroll(x, y, &self.scroll_x, self.sticky_scroll())?;
        loop {
            if self.page().is_text_control(node) {
                return Some(node);
            }
            node = self.page().document().node(node)?.parent()?;
        }
    }

    fn caret_in_control(&self, node: NodeId, x: f32, _y: f32) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        // Prefer the synthetic text box; fall back to the control box itself.
        let layout_box = layout
            .boxes()
            .iter()
            .find(|b| {
                b.text().is_some()
                    && b.node()
                        .and_then(|n| self.page().document().node(n).and_then(|n| n.parent()))
                        == Some(node)
            })
            .or_else(|| layout.boxes().iter().find(|b| b.node() == Some(node)))?;
        let content = layout_box.content();
        let font_size = layout_box.font_size();
        let line_height = layout_box.line_height();
        let face = layout_box.text_face();
        let style = nav_engine::TextStyle::new(font_size)
            .with_line_height(line_height)
            .with_letter_spacing(layout_box.letter_spacing())
            .with_face(face)
            .with_family(layout_box.text_family());
        let engine = layout.text_engine();
        let local_x = (x - content.x).max(0.0);
        let mut cursor = 0.0f32;
        let text = self.form_field.text();
        for (idx, ch) in text.char_indices() {
            let adv = engine.advance(ch, style);
            let mid = cursor + adv / 2.0;
            if local_x < mid {
                return Some(idx);
            }
            cursor += adv;
            let _ = idx;
        }
        Some(text.len())
    }

    /// Returns a checkable control under the pointer, if any.
    fn checkable_under_cursor(&self) -> Option<NodeId> {
        let layout = self.layout.as_ref()?;
        let (x, y) = self.document_point()?;
        let mut node = layout.hit_test_at_scroll(x, y, &self.scroll_x, self.sticky_scroll())?;
        loop {
            if self.page().is_checkable_control(node) {
                return Some(node);
            }
            node = self.page().document().node(node)?.parent()?;
        }
    }

    /// Nearest DOM element for a hit-tested node.
    fn element_for_node(&self, mut node: NodeId) -> Option<NodeId> {
        loop {
            let data = self.page().document().node(node)?.data();
            if matches!(data, nav_engine::NodeData::Element(_)) {
                return Some(node);
            }
            node = self.page().document().node(node)?.parent()?;
        }
    }

    /// Element currently under the pointer, or `None` when the pointer is over
    /// chrome / outside the page.
    fn hovered_element_under_cursor(&self) -> Option<NodeId> {
        if self.cursor.1 < self.chrome_layout().height as f32 || self.scroll_drag.is_some() {
            return None;
        }
        let layout = self.layout.as_ref()?;
        let (x, y) = self.document_point()?;
        let node = layout.hit_test_at_scroll(x, y, &self.scroll_x, self.sticky_scroll())?;
        self.element_for_node(node)
    }

    fn sync_interaction_state(&mut self) {
        let state = InteractionState {
            hovered: self.hovered_node,
            focused: self.focused_control,
            active: self.active_node,
        };
        if self.page.page_mut().set_interaction_state(state) {
            self.invalidate_page();
        }
    }

    /// Writes the editor's text back to the focused control and clears focus.
    fn blur_form_field(&mut self) {
        let Some(node) = self.focused_control.take() else {
            return;
        };
        let value = self.form_field.text().to_owned();
        self.page.page_mut().set_control_value(node, &value);
        self.form_field.blur();
        self.invalidate_page();
        self.sync_interaction_state();
    }

    /// Writes the current editor text back to the focused control without
    /// clearing focus, so typed text becomes visible in the page.
    fn sync_form_field(&mut self) {
        let Some(node) = self.focused_control else {
            return;
        };
        let value = self.form_field.text().to_owned();
        self.page.page_mut().set_control_value(node, &value);
        self.invalidate_page();
    }

    /// Types into the focused form field, or submits its form on Enter.
    fn form_field_key(
        &mut self,
        event: &KeyEvent,
        character: Option<&str>,
        shortcut: bool,
        shift: bool,
    ) {
        let word = shortcut;
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => {
                let Some(node) = self.focused_control.take() else {
                    return;
                };
                let value = self.form_field.text().to_owned();
                self.page.page_mut().set_control_value(node, &value);
                self.form_field.blur();
                let submission = self.page().form_submission_for_control(node);
                self.invalidate_page();
                if let Some(submission) = submission {
                    self.navigate_form(submission);
                }
            }
            Key::Named(NamedKey::Escape | NamedKey::Tab) => self.blur_form_field(),
            Key::Named(NamedKey::Backspace) => self.form_field.backspace(word),
            Key::Named(NamedKey::Delete) => self.form_field.delete(word),
            Key::Named(NamedKey::ArrowLeft) => self.form_field.move_left(shift, word),
            Key::Named(NamedKey::ArrowRight) => self.form_field.move_right(shift, word),
            Key::Named(NamedKey::Home) => self.form_field.move_home(shift),
            Key::Named(NamedKey::End) => self.form_field.move_end(shift),
            _ if shortcut => match character {
                Some("a") => self.form_field.select_all(),
                Some("c") => {
                    let text = self.form_field.selected_text().to_owned();
                    if !text.is_empty()
                        && let Some(clipboard) = self.clipboard()
                    {
                        let _ = clipboard.set_text(text);
                    }
                }
                Some("x") => {
                    let text = self.form_field.cut();
                    if !text.is_empty()
                        && let Some(clipboard) = self.clipboard()
                    {
                        let _ = clipboard.set_text(text);
                    }
                }
                Some("v") => {
                    if let Some(text) = self.clipboard().and_then(|c| c.get_text().ok()) {
                        self.form_field.insert(&text);
                    }
                }
                _ => return,
            },
            _ => match event.text.as_deref() {
                Some(text) if !text.chars().all(char::is_control) => self.form_field.insert(text),
                _ => return,
            },
        }
        if self.focused_control.is_some() {
            self.sync_form_field();
            self.show_status(format!("Saisie : {}", self.form_field.text()));
        }
        self.request_redraw();
    }

    /// Recomputes what is under the pointer: toolbar control, target, cursor.
    fn update_hover(&mut self) {
        let chrome = self.chrome_layout();
        let (hover, link, text_field) = if self.cursor.1 < chrome.height as f32 {
            (chrome.hit(self.cursor.0, self.cursor.1), None, false)
        } else if self.scroll_drag.is_some() {
            (None, None, false)
        } else {
            (
                None,
                self.link_under_cursor(),
                self.control_under_cursor().is_some() || self.checkable_under_cursor().is_some(),
            )
        };
        let icon = match (hover, &link, text_field) {
            (Some(ChromeTarget::Address), _, _) => CursorIcon::Text,
            (_, _, true) => CursorIcon::Text,
            (_, Some(_), _) => CursorIcon::Pointer,
            _ => CursorIcon::Default,
        };
        if icon != self.cursor_icon {
            self.cursor_icon = icon;
            if let Some(window) = &self.window {
                window.set_cursor(icon);
            }
        }
        let hovered_node = self.hovered_element_under_cursor();
        let link_url = link.as_ref().map(Target::url);
        let changed = hover != self.chrome_hover
            || link_url != self.hovered_link.as_ref()
            || hovered_node != self.hovered_node;
        self.chrome_hover = hover;
        self.hovered_link = link_url.cloned();
        self.hovered_node = hovered_node;
        if changed {
            self.sync_interaction_state();
            self.request_redraw();
        }
    }

    fn mouse_pressed(&mut self) {
        let chrome = self.chrome_layout();
        if self.cursor.1 < chrome.height as f32 {
            self.blur_form_field();
            let target = chrome.hit(self.cursor.0, self.cursor.1);
            self.chrome_pressed = target;
            self.active_node = None;
            self.sync_interaction_state();
            if target == Some(ChromeTarget::Address) {
                if self.address.is_focused() {
                    let position = self.chrome.caret_at(&chrome, &self.address, self.cursor.0);
                    let now = Instant::now();
                    let double = self
                        .last_address_click
                        .is_some_and(|last| now.duration_since(last) < DOUBLE_CLICK);
                    if double {
                        self.address.select_word_at(position);
                        self.last_address_click = None;
                    } else {
                        self.address.set_caret(position, self.modifiers.shift_key());
                        self.selecting_text = true;
                        self.last_address_click = Some(now);
                    }
                } else {
                    self.address.focus_and_select_all();
                    self.last_address_click = Some(Instant::now());
                }
            } else if self.address.is_focused() {
                self.address.blur();
            }
            self.request_redraw();
            return;
        }

        if self.address.is_focused() {
            self.address.blur();
            self.request_redraw();
        }
        let Some((x, y)) = self.page_point() else {
            return;
        };
        if self.begin_scroll(x, y) {
            return;
        }
        let pressed_element = self.hovered_element_under_cursor();
        let checkable = self.checkable_under_cursor();
        if let Some(node) = checkable {
            self.blur_form_field();
            self.pressed_link = None;
            self.pressed_checkable = Some(node);
            self.active_node = Some(node);
            self.sync_interaction_state();
            return;
        }
        let target = self.link_under_cursor();
        let control = self.control_under_cursor();
        if let Some(node) = control {
            if self.focused_control != Some(node) {
                self.blur_form_field();
                let value = self.page().control_value(node);
                self.focused_control = Some(node);
                self.form_field.set_text(value);
            }
            let caret = self
                .caret_in_control(node, x, y)
                .unwrap_or(self.form_field.text().len());
            self.form_field.set_caret(caret, self.modifiers.shift_key());
            self.address.blur();
            self.active_node = Some(node);
            self.show_status("Champ de formulaire : saisissez votre texte".to_owned());
            self.sync_interaction_state();
            self.request_redraw();
            return;
        }
        self.blur_form_field();
        let has_target = target.is_some();
        self.pressed_link = target;
        self.pressed_checkable = None;
        self.active_node = if has_target { pressed_element } else { None };
        self.sync_interaction_state();
    }

    fn mouse_released(&mut self) {
        self.selecting_text = false;
        self.active_node = None;
        if self.scroll_drag.take().is_some() {
            self.sync_interaction_state();
            self.update_hover();
            self.request_redraw();
            return;
        }
        if let Some(pressed) = self.chrome_pressed.take() {
            let chrome = self.chrome_layout();
            if chrome.hit(self.cursor.0, self.cursor.1) == Some(pressed) {
                match pressed {
                    ChromeTarget::Back => self.go(-1),
                    ChromeTarget::Forward => self.go(1),
                    ChromeTarget::Reload if self.loading.is_some() => self.stop(),
                    ChromeTarget::Reload => self.reload(),
                    ChromeTarget::Address => {}
                }
            }
            self.request_redraw();
            return;
        }
        if let Some(node) = self.pressed_checkable.take() {
            if self.checkable_under_cursor() == Some(node) {
                self.click_page_at_cursor();
                if self.page.page_mut().toggle_checkable(node) {
                    self.invalidate_page();
                }
                self.report_scripts(false);
            }
            self.sync_interaction_state();
            self.update_hover();
            return;
        }
        if let Some(pressed) = self.pressed_link.take() {
            if self.link_under_cursor().as_ref() == Some(&pressed) {
                self.click_page_at_cursor();
                let url = pressed.url();
                // A web page may not open local files; typing the path still works.
                if url.scheme() == "file" && self.page().url().scheme() != "file" {
                    self.show_status("Lien vers un fichier local bloqué".to_owned());
                    self.sync_interaction_state();
                    return;
                }
                self.navigate_target(pressed, NavigationKind::Push);
            } else {
                self.sync_interaction_state();
                self.update_hover();
            }
        } else {
            self.click_page_at_cursor();
            self.sync_interaction_state();
            self.update_hover();
        }
    }

    // ----- keyboard -----------------------------------------------------

    fn clipboard(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.clipboard.is_none() {
            self.clipboard = arboard::Clipboard::new().ok();
        }
        self.clipboard.as_mut()
    }

    fn key_pressed(&mut self, event: &KeyEvent) {
        let ctrl = self.modifiers.control_key();
        let alt = self.modifiers.alt_key();
        let shift = self.modifiers.shift_key();
        // AltGr arrives as Ctrl+Alt on Windows and must still type text.
        let shortcut = ctrl && !alt;
        // Shortcuts match the character of the key in the current layout,
        // ignoring Ctrl and Shift, so Ctrl+L is "l" on QWERTY and AZERTY.
        let character = match event.key_without_modifiers() {
            Key::Character(text) => Some(text.to_lowercase()),
            _ => None,
        };
        let typed = match &event.logical_key {
            Key::Character(text) => Some(text.as_str()),
            _ => None,
        };
        let physical = match event.physical_key {
            PhysicalKey::Code(code) => Some(code),
            PhysicalKey::Unidentified(_) => None,
        };

        // Shortcuts that work everywhere.
        match &event.logical_key {
            Key::Named(NamedKey::F6) => return self.focus_address(),
            Key::Named(NamedKey::F5 | NamedKey::BrowserRefresh) => {
                if !event.repeat {
                    self.reload();
                }
                return;
            }
            Key::Named(NamedKey::BrowserBack) => return self.go(-1),
            Key::Named(NamedKey::BrowserForward) => return self.go(1),
            Key::Named(NamedKey::ArrowLeft) if alt && !ctrl => return self.go(-1),
            Key::Named(NamedKey::ArrowRight) if alt && !ctrl => return self.go(1),
            _ => {}
        }
        if shortcut {
            let zoom_in = matches!(character.as_deref(), Some("+" | "="))
                || typed == Some("+")
                || matches!(physical, Some(KeyCode::NumpadAdd | KeyCode::Equal));
            let zoom_out = character.as_deref() == Some("-")
                || typed == Some("-")
                || matches!(physical, Some(KeyCode::NumpadSubtract | KeyCode::Minus));
            let zoom_reset = matches!(character.as_deref(), Some("0" | "à"))
                || matches!(physical, Some(KeyCode::Digit0 | KeyCode::Numpad0));
            if zoom_in {
                return self.step_zoom(1);
            }
            if zoom_out {
                return self.step_zoom(-1);
            }
            if zoom_reset {
                return self.set_zoom(self.base_zoom);
            }
            match character.as_deref() {
                Some("l") => return self.focus_address(),
                Some("r") => {
                    if !event.repeat {
                        self.reload();
                    }
                    return;
                }
                _ => {}
            }
        }
        if alt && !ctrl && character.as_deref() == Some("d") {
            return self.focus_address();
        }

        if self.address.is_focused() {
            self.address_key(event, character.as_deref(), shortcut, shift);
        } else if self.focused_control.is_some() {
            self.form_field_key(event, character.as_deref(), shortcut, shift);
        } else if !shortcut && !alt && !event.repeat && character.as_deref() == Some("t") {
            self.toggle_color_scheme();
        } else {
            self.page_key(event, shift);
        }
    }

    /// Switches between light and dark `prefers-color-scheme`, re-evaluating
    /// every `@media` rule without reloading the document.
    fn toggle_color_scheme(&mut self) {
        let dark = !self.page().prefers_dark();
        if self.page.page_mut().set_prefers_dark(dark) {
            self.layout = None;
            self.page_canvas = None;
            self.show_status(format!(
                "Schéma de couleurs : {}",
                if dark { "sombre" } else { "clair" }
            ));
        }
    }

    fn focus_address(&mut self) {
        self.address.focus_and_select_all();
        self.request_redraw();
    }

    fn address_key(
        &mut self,
        event: &KeyEvent,
        character: Option<&str>,
        shortcut: bool,
        shift: bool,
    ) {
        let word = shortcut;
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => self.submit_address(),
            Key::Named(NamedKey::Escape) => {
                if self.loading.is_some() {
                    self.stop();
                }
                let url = self.page().url().clone();
                self.address.set_text(address_text(&url));
                self.address.blur();
            }
            Key::Named(NamedKey::Tab) => self.address.blur(),
            Key::Named(NamedKey::Backspace) => self.address.backspace(word),
            Key::Named(NamedKey::Delete) => self.address.delete(word),
            Key::Named(NamedKey::ArrowLeft) => self.address.move_left(shift, word),
            Key::Named(NamedKey::ArrowRight) => self.address.move_right(shift, word),
            Key::Named(NamedKey::Home) => self.address.move_home(shift),
            Key::Named(NamedKey::End) => self.address.move_end(shift),
            _ if shortcut => match character {
                Some("a") => self.address.select_all(),
                Some("c") => {
                    let text = self.address.selected_text().to_owned();
                    if !text.is_empty()
                        && let Some(clipboard) = self.clipboard()
                    {
                        let _ = clipboard.set_text(text);
                    }
                }
                Some("x") => {
                    let text = self.address.cut();
                    if !text.is_empty()
                        && let Some(clipboard) = self.clipboard()
                    {
                        let _ = clipboard.set_text(text);
                    }
                }
                Some("v") => {
                    if let Some(text) = self.clipboard().and_then(|c| c.get_text().ok()) {
                        self.address.insert(&text);
                    }
                }
                _ => return,
            },
            _ => match event.text.as_deref() {
                Some(text) if !text.chars().all(char::is_control) => self.address.insert(text),
                _ => return,
            },
        }
        self.request_redraw();
    }

    fn page_key(&mut self, event: &KeyEvent, shift: bool) {
        let page = self.viewport().1 as f32 / self.zoom * 0.9;
        let delta = match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.stop();
                return;
            }
            Key::Named(NamedKey::ArrowDown) => LINE_SCROLL,
            Key::Named(NamedKey::ArrowUp) => -LINE_SCROLL,
            Key::Named(NamedKey::PageDown) => page,
            Key::Named(NamedKey::PageUp) => -page,
            Key::Named(NamedKey::Space) if shift => -page,
            Key::Named(NamedKey::Space) => page,
            Key::Named(NamedKey::Home) => -f32::MAX,
            Key::Named(NamedKey::End) => f32::MAX,
            Key::Named(NamedKey::ArrowLeft) => {
                self.scroll_horizontally(-LINE_SCROLL);
                return;
            }
            Key::Named(NamedKey::ArrowRight) => {
                self.scroll_horizontally(LINE_SCROLL);
                return;
            }
            Key::Character(text) if text.eq_ignore_ascii_case("r") && !event.repeat => {
                self.reload();
                return;
            }
            _ => return,
        };
        self.set_scroll_y(self.scroll_y + delta);
    }

    // ----- painting -------------------------------------------------------

    fn ensure_layout(&mut self, viewport: (u32, u32)) {
        let key = (viewport, self.zoom);
        if self.layout.is_some() && self.layout_key == key {
            return;
        }
        let css_width = viewport.0 as f32 / self.zoom;
        let css_height = viewport.1 as f32 / self.zoom;
        // `@media` depends on the CSS pixel width, which changes on resize
        // and zoom. Restyle before building the layout so both agree.
        self.page.set_viewport_width(css_width);
        let layout = self.page().layout_with_viewport(css_width, css_height);
        self.layout = Some(layout);
        self.layout_key = key;
        self.generation += 1;

        if let Some(scroll) = self.pending_scroll.take() {
            self.scroll_y = scroll;
        }
        if let Some(fragment) = self.pending_fragment.take() {
            let offset = self
                .layout
                .as_ref()
                .and_then(|layout| self.page().fragment_offset(layout, &fragment));
            if let Some(offset) = offset {
                self.scroll_y = offset;
            }
        }
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll_y());
        let areas = self
            .layout
            .as_ref()
            .map(LayoutTree::scrollable_areas)
            .unwrap_or_default();
        for area in areas {
            if let Some(offset) = self.scroll_x.get_mut(&area.node) {
                *offset = offset.clamp(0.0, area.max_scroll_x);
            }
        }
        self.scroll_x_version += 1;
    }

    fn paint_focused_control(&self, canvas: &mut Canvas, layout: &LayoutTree) {
        let Some(node) = self.focused_control else {
            return;
        };
        let Some(layout_box) = layout.boxes().iter().find(|b| b.node() == Some(node)) else {
            return;
        };
        let content = layout_box.content();
        let font_size = layout_box.font_size() * self.zoom;
        let line_height = layout_box.line_height() * self.zoom;
        let face = layout_box.text_face();
        let style = nav_engine::TextStyle::new(font_size)
            .with_line_height(line_height)
            .with_letter_spacing(layout_box.letter_spacing() * self.zoom)
            .with_face(face)
            .with_family(layout_box.text_family());
        let engine = layout.text_engine();
        let text = self.form_field.text();
        let mut caret = self.form_field.caret().min(text.len());
        while caret > 0 && !text.is_char_boundary(caret) {
            caret -= 1;
        }
        let prefix = &text[..caret];
        let prefix_width = prefix
            .chars()
            .map(|ch| engine.advance(ch, style))
            .sum::<f32>();
        let metrics = engine.line_metrics(style);
        let natural_height = metrics.ascent + metrics.descent;
        let half_leading = ((line_height - natural_height) / 2.0).max(0.0);
        let x = (content.x * self.zoom + prefix_width).round() as i32;
        let y = ((content.y - self.scroll_y) * self.zoom + half_leading).round() as i32;
        let h = natural_height.max(font_size).round().max(1.0) as i32;
        canvas.fill_rect(x, y, 1, h, layout_box.color());
    }

    fn render(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        let size = window.inner_size();
        let (Some(width), Some(height)) =
            (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            return;
        };

        let chrome_layout = self.chrome_layout();
        let viewport = self.viewport();
        let page_canvas = if viewport.1 > 0 {
            self.ensure_layout(viewport);
            let key = PaintKey {
                generation: self.generation,
                size: viewport,
                zoom: self.zoom,
                scroll_y: self.scroll_y,
                scroll_x_version: self.scroll_x_version,
            };
            let stale = self
                .page_canvas
                .as_ref()
                .is_none_or(|(cached, _)| *cached != key);
            if stale && let Some(layout) = &self.layout {
                let canvas = self.page().render_layout_zoomed(
                    layout,
                    viewport.0,
                    viewport.1,
                    self.scroll_y,
                    &self.scroll_x,
                    self.zoom,
                );
                self.page_canvas = Some((key, canvas));
            }
            self.page_canvas.as_ref().map(|(_, canvas)| canvas)
        } else {
            None
        };

        let progress = self.loading.as_ref().map_or(0.0, |loading| {
            (loading.started.elapsed().as_secs_f32() / 1.4).fract()
        });
        let state = ChromeState {
            address: &self.address,
            can_go_back: self.history.can_go_back(),
            can_go_forward: self.history.can_go_forward(),
            loading: self.loading.is_some(),
            progress,
            hover: self.chrome_hover,
            pressed: self.chrome_pressed,
        };
        let chrome_canvas = self.chrome.render(&chrome_layout, &state);

        let status_text = self
            .status
            .as_ref()
            .map(|(message, _)| message.clone())
            .or_else(|| self.hovered_link.as_ref().map(Url::to_string));
        let status = status_text.map(|message| {
            render_status(&self.ui_text, &message, size.width / 2, chrome_layout.scale)
        });

        let mut page_canvas = page_canvas.cloned();
        if let (Some(canvas), Some(layout)) = (page_canvas.as_mut(), self.layout.as_ref()) {
            self.paint_focused_control(canvas, layout);
        }

        let Some(surface) = self.surface.as_mut() else {
            return;
        };
        if surface.resize(width, height).is_err() {
            return;
        }
        let Ok(mut buffer) = surface.buffer_mut() else {
            return;
        };
        compose_frame(
            &mut buffer,
            size.width,
            size.height,
            &FrameParts {
                layout: &chrome_layout,
                state: &state,
                chrome: &chrome_canvas,
                page: page_canvas.as_ref(),
                status: status.as_ref(),
            },
        );
        let _ = buffer.present();
    }
}

impl ApplicationHandler<UserEvent> for ViewerApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let attributes = Window::default_attributes()
            .with_title("Nav")
            .with_inner_size(LogicalSize::new(self.initial_size.0, self.initial_size.1));
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Rc::new(window),
            Err(error) => {
                eprintln!("nav-viewer: failed to create window: {error}");
                event_loop.exit();
                return;
            }
        };
        let context = match Context::new(window.clone()) {
            Ok(context) => context,
            Err(error) => {
                eprintln!("nav-viewer: failed to create graphics context: {error}");
                event_loop.exit();
                return;
            }
        };
        let surface = match Surface::new(&context, window.clone()) {
            Ok(surface) => surface,
            Err(error) => {
                eprintln!("nav-viewer: failed to create surface: {error}");
                event_loop.exit();
                return;
            }
        };

        self.base_zoom = window.scale_factor() as f32;
        self.zoom = self.base_zoom;
        self.context = Some(context);
        self.surface = Some(surface);
        self.window = Some(window);
        if self.focus_address_on_start {
            self.address.focus_and_select_all();
        }
        if let Some(url) = self.start_url.take() {
            self.navigate(url, NavigationKind::Push);
        }
        self.request_redraw();
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Loaded {
                id,
                request,
                outcome,
            } => {
                // A newer navigation or Stop made this result stale.
                if self
                    .loading
                    .as_ref()
                    .is_some_and(|loading| loading.id == id)
                {
                    self.finish_load(request, outcome);
                }
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.run_timers();
        let now = Instant::now();
        if self
            .status
            .as_ref()
            .is_some_and(|(_, deadline)| *deadline <= now)
        {
            self.status = None;
            self.request_redraw();
        }
        let script_deadline = self
            .page
            .next_timeout()
            .map(|ms| now + Duration::from_secs_f64((ms / 1000.0).max(0.0)));
        if self.loading.is_some() {
            // Animate the progress bar.
            event_loop.set_control_flow(ControlFlow::WaitUntil(now + Duration::from_millis(16)));
            self.request_redraw();
        } else {
            let status_deadline = self.status.as_ref().map(|(_, deadline)| *deadline);
            match (status_deadline, script_deadline) {
                (Some(a), Some(b)) => {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(a.min(b)));
                }
                (Some(deadline), None) | (None, Some(deadline)) => {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
                }
                (None, None) => event_loop.set_control_flow(ControlFlow::Wait),
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => self.render(),
            WindowEvent::Resized(_) => self.request_redraw(),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                let relative = self.zoom / self.base_zoom;
                self.base_zoom = scale_factor as f32;
                self.zoom = relative * self.base_zoom;
                self.layout = None;
                self.request_redraw();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (delta_x, delta_y) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => {
                        (x * LINE_SCROLL * self.zoom, -y * LINE_SCROLL * self.zoom)
                    }
                    MouseScrollDelta::PixelDelta(position) => {
                        (position.x as f32, -position.y as f32)
                    }
                };
                if self.modifiers.control_key() {
                    if delta_y != 0.0 {
                        self.step_zoom(if delta_y < 0.0 { 1 } else { -1 });
                    }
                    return;
                }
                let (horizontal, vertical) = if self.modifiers.shift_key() {
                    (delta_y, 0.0)
                } else {
                    (delta_x, delta_y)
                };
                let mut consumed = false;
                // Prefer the dominant axis: touchpads often report small stray
                // deltas on the other axis, which must not swallow page scroll.
                if horizontal.abs() > vertical.abs() {
                    if horizontal.abs() > 0.0 {
                        consumed = self.scroll_horizontally(horizontal / self.zoom);
                    }
                    if !consumed && vertical.abs() > 0.0 {
                        self.set_scroll_y(self.scroll_y + vertical / self.zoom);
                    }
                } else {
                    if vertical.abs() > 0.0 {
                        self.set_scroll_y(self.scroll_y + vertical / self.zoom);
                        consumed = true;
                    }
                    if !consumed && horizontal.abs() > 0.0 {
                        self.scroll_horizontally(horizontal / self.zoom);
                    }
                }
                self.update_hover();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed {
                    self.key_pressed(&event);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x as f32, position.y as f32);
                if self.selecting_text {
                    let chrome = self.chrome_layout();
                    let caret = self.chrome.caret_at(&chrome, &self.address, self.cursor.0);
                    self.address.set_caret(caret, true);
                    self.request_redraw();
                } else if self.scroll_drag.is_some() {
                    self.update_scroll_drag();
                }
                self.update_hover();
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor = (-1.0, -1.0);
                self.update_hover();
            }
            WindowEvent::MouseInput { state, button, .. } => match (button, state) {
                (MouseButton::Left, ElementState::Pressed) => self.mouse_pressed(),
                (MouseButton::Left, ElementState::Released) => self.mouse_released(),
                (MouseButton::Back, ElementState::Pressed) => self.go(-1),
                (MouseButton::Forward, ElementState::Pressed) => self.go(1),
                _ => {}
            },
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
            }
            WindowEvent::DroppedFile(path) => {
                if let Some(url) = file_url(&path) {
                    self.navigate(url, NavigationKind::Push);
                }
            }
            _ => {}
        }
    }
}

/// Returns whether two URLs name the same document, ignoring fragments.
fn same_document(a: &Url, b: &Url) -> bool {
    let mut a = a.clone();
    let mut b = b.clone();
    a.set_fragment(None);
    b.set_fragment(None);
    a == b
}

/// What the address bar shows for a URL. The start page shows the
/// placeholder instead of its internal address.
fn address_text(url: &Url) -> String {
    if url.as_str() == START_URL {
        String::new()
    } else {
        url.to_string()
    }
}

/// Resolves the command-line argument to the first URL to open. Existing
/// paths and names that look like files open locally; anything else is
/// read like address bar input.
pub fn start_url(target: Option<&str>, current_dir: Option<&Path>) -> Result<Url, String> {
    let Some(target) = target else {
        return Url::parse(START_URL).map_err(|error| error.to_string());
    };
    let path = Path::new(target);
    let file_like = [".html", ".htm", ".xhtml", ".txt"]
        .iter()
        .any(|extension| target.to_ascii_lowercase().ends_with(extension));
    let has_scheme =
        target.contains("://") || target.starts_with("about:") || target.starts_with("data:");
    if path.exists() || (file_like && !has_scheme) {
        let path = match current_dir {
            Some(dir) if path.is_relative() => dir.join(path),
            _ => path.to_path_buf(),
        };
        return file_url(&path).ok_or_else(|| format!("`{target}` is not a valid path"));
    }
    parse_address(target, current_dir).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_scroll_maps_thumb_travel_to_the_scroll_range() {
        // A quarter-long thumb has three quarters of the track to travel.
        assert!((drag_scroll(0.0, 75.0, 300.0, 100.0, 25.0) - 300.0).abs() < 0.001);
        assert_eq!(drag_scroll(0.0, 500.0, 300.0, 100.0, 25.0), 300.0);
        assert_eq!(drag_scroll(300.0, -500.0, 300.0, 100.0, 25.0), 0.0);
    }

    #[test]
    fn same_document_ignores_fragments() {
        let a = Url::parse("https://example.com/page#one").expect("URL");
        let b = Url::parse("https://example.com/page#two").expect("URL");
        let c = Url::parse("https://example.com/other#one").expect("URL");
        assert!(same_document(&a, &b));
        assert!(!same_document(&a, &c));
    }

    #[test]
    fn start_page_shows_an_empty_address() {
        assert_eq!(address_text(&Url::parse(START_URL).expect("URL")), "");
        let url = Url::parse("https://example.com/").expect("URL");
        assert_eq!(address_text(&url), "https://example.com/");
    }

    #[test]
    fn start_url_defaults_to_the_start_page() {
        assert_eq!(start_url(None, None).expect("URL").as_str(), START_URL);
    }

    #[test]
    fn start_url_opens_missing_html_files_locally() {
        let dir = std::env::temp_dir();
        let url = start_url(Some("absent-page.html"), Some(&dir)).expect("URL");
        assert_eq!(url.scheme(), "file");
        assert!(url.path().ends_with("/absent-page.html"));
    }

    #[test]
    fn start_url_reads_addresses() {
        let url = start_url(Some("example.com"), None).expect("URL");
        assert_eq!(url.as_str(), "https://example.com/");
        let url = start_url(Some("https://example.com/a.html"), None).expect("URL");
        assert_eq!(url.as_str(), "https://example.com/a.html");
    }
}
