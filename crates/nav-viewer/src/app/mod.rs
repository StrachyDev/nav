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

mod navigation;
mod scroll;
mod state;
use state::{Loading, NavigationKind, PaintKey, ScrollDrag, ScrollTarget};
pub use state::{Request, Target, UserEvent, drag_scroll};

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
}

mod input;
mod paint;
mod support;
pub use support::{address_text, same_document, start_url};

mod handler;
