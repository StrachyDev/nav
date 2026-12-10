// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::env;
use std::ffi::{OsStr, OsString};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

use nav_engine::{
    LayoutTree, Page, Rect, ScrollableArea, Scrollbar, horizontal_scrollbar, vertical_scrollbar,
};
use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

const DEFAULT_WIDTH: u32 = 800;
const DEFAULT_HEIGHT: u32 = 600;
const USAGE: &str = "usage: nav-viewer <file.html> [--width pixels] [--height pixels]\n\nLoads a local UTF-8 HTML file and displays it in a window. --width and --height set the initial window size. Press R or F5 to reload the file from disk; a failed reload keeps the current frame.";

#[derive(Debug, PartialEq, Eq)]
struct Options {
    path: PathBuf,
    width: u32,
    height: u32,
}

fn parse_args(arguments: impl IntoIterator<Item = OsString>) -> Result<Options, String> {
    let mut arguments = arguments.into_iter();
    let Some(path) = arguments.next() else {
        return Err("missing file path".to_owned());
    };
    let mut options = Options {
        path: PathBuf::from(path),
        width: DEFAULT_WIDTH,
        height: DEFAULT_HEIGHT,
    };
    while let Some(argument) = arguments.next() {
        match argument.to_string_lossy().as_ref() {
            "--width" => {
                let Some(value) = arguments.next() else {
                    return Err("--width expects a positive number of pixels".to_owned());
                };
                options.width = parse_size(&value, "--width")?;
            }
            "--height" => {
                let Some(value) = arguments.next() else {
                    return Err("--height expects a positive number of pixels".to_owned());
                };
                options.height = parse_size(&value, "--height")?;
            }
            _ => return Err("unexpected argument".to_owned()),
        }
    }
    Ok(options)
}

fn parse_size(value: &OsStr, option: &str) -> Result<u32, String> {
    match value.to_string_lossy().parse::<u32>() {
        Ok(value) if value > 0 => Ok(value),
        _ => Err(format!("{option} expects a positive number of pixels")),
    }
}

fn window_title(page: &Page) -> String {
    let name = page
        .source()
        .path()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy())
        .unwrap_or_else(|| "page".into());
    format!("Nav — {name}")
}

fn main() -> ExitCode {
    let options = match parse_args(env::args_os().skip(1)) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("nav-viewer: {error}");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    let page = match Page::load(&options.path) {
        Ok(page) => page,
        Err(error) => {
            eprintln!("nav-viewer: {error}");
            return ExitCode::FAILURE;
        }
    };

    let event_loop = match EventLoop::new() {
        Ok(event_loop) => event_loop,
        Err(error) => {
            eprintln!("nav-viewer: failed to create event loop: {error}");
            return ExitCode::FAILURE;
        }
    };

    let mut app = ViewerApp::new(page, options.width, options.height);
    if let Err(error) = event_loop.run_app(&mut app) {
        eprintln!("nav-viewer: {error}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

/// The scrollbar currently being dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScrollTarget {
    Page,
    Area(nav_dom::NodeId),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ScrollDrag {
    target: ScrollTarget,
    start: (f32, f32),
    start_scroll: f32,
    max_scroll: f32,
    track_length: f32,
    thumb_length: f32,
}

fn contains(rect: Rect, x: f32, y: f32) -> bool {
    x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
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

struct ViewerApp {
    page: Page,
    initial_size: (u32, u32),
    layout: Option<LayoutTree>,
    layout_size: (u32, u32),
    window: Option<Rc<Window>>,
    context: Option<Context<Rc<Window>>>,
    surface: Option<Surface<Rc<Window>, Rc<Window>>>,
    scroll_y: f32,
    scroll_x: HashMap<nav_dom::NodeId, f32>,
    scroll_drag: Option<ScrollDrag>,
    cursor: (f32, f32),
    modifiers: ModifiersState,
}

impl ViewerApp {
    fn new(page: Page, width: u32, height: u32) -> Self {
        Self {
            page,
            initial_size: (width, height),
            layout: None,
            layout_size: (0, 0),
            window: None,
            context: None,
            surface: None,
            scroll_y: 0.0,
            scroll_x: HashMap::new(),
            scroll_drag: None,
            cursor: (0.0, 0.0),
            modifiers: ModifiersState::empty(),
        }
    }

    fn request_redraw(&self) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn page_scrollbar(&self) -> Option<Scrollbar> {
        let layout = self.layout.as_ref()?;
        vertical_scrollbar(
            self.layout_size.0 as f32,
            self.layout_size.1 as f32,
            layout.content_height(),
            self.scroll_y,
        )
    }

    fn area_scrollbar(&self, area: &ScrollableArea) -> Option<Scrollbar> {
        let offset = self.scroll_x.get(&area.node).copied().unwrap_or(0.0);
        let rect = Rect {
            y: area.rect.y - self.scroll_y,
            ..area.rect
        };
        horizontal_scrollbar(rect, area.max_scroll_x, offset)
    }

    /// Starts dragging a scrollbar or pages towards a click on its track.
    fn begin_scroll(&mut self, x: f32, y: f32) {
        let Some(layout) = self.layout.as_ref() else {
            return;
        };
        let content_height = layout.content_height();
        let areas = layout.scrollable_areas();
        let page = self.page_scrollbar();
        let area_bars: Vec<_> = areas
            .into_iter()
            .filter_map(|area| self.area_scrollbar(&area).map(|bar| (area, bar)))
            .collect();

        // Container bars are painted after the page bar, so they win overlaps.
        for (area, bar) in &area_bars {
            if !contains(bar.track, x, y) {
                continue;
            }
            if contains(bar.thumb, x, y) {
                let offset = self.scroll_x.get(&area.node).copied().unwrap_or(0.0);
                self.scroll_drag = Some(ScrollDrag {
                    target: ScrollTarget::Area(area.node),
                    start: (x, y),
                    start_scroll: offset,
                    max_scroll: area.max_scroll_x,
                    track_length: bar.track.width,
                    thumb_length: bar.thumb.width,
                });
            } else {
                let step = if x < bar.thumb.x {
                    -area.rect.width
                } else {
                    area.rect.width
                };
                let offset = self.scroll_x.entry(area.node).or_default();
                *offset = (*offset + step).clamp(0.0, area.max_scroll_x);
            }
            self.request_redraw();
            return;
        }

        let Some(bar) = page else {
            return;
        };
        if !contains(bar.track, x, y) {
            return;
        }
        if contains(bar.thumb, x, y) {
            self.scroll_drag = Some(ScrollDrag {
                target: ScrollTarget::Page,
                start: (x, y),
                start_scroll: self.scroll_y,
                max_scroll: (content_height - self.layout_size.1 as f32).max(0.0),
                track_length: bar.track.height,
                thumb_length: bar.thumb.height,
            });
        } else {
            let step = if y < bar.thumb.y {
                -(self.layout_size.1 as f32)
            } else {
                self.layout_size.1 as f32
            };
            self.scroll_y = (self.scroll_y + step).max(0.0);
        }
        self.request_redraw();
    }

    fn update_scroll_drag(&mut self, x: f32, y: f32) {
        let Some(drag) = self.scroll_drag else {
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
        );
        match drag.target {
            ScrollTarget::Page => self.scroll_y = next,
            ScrollTarget::Area(node) => {
                self.scroll_x.insert(node, next);
            }
        }
        self.request_redraw();
    }

    /// Reloads the page from disk, keeping the current frame when it fails.
    fn reload(&mut self) {
        let Some(path) = self.page.source().path().map(|path| path.to_path_buf()) else {
            return;
        };
        match Page::load(&path) {
            Ok(page) => {
                self.page = page;
                self.layout = None;
                self.layout_size = (0, 0);
                // Content and node identifiers belong to the old document.
                self.scroll_y = 0.0;
                self.scroll_x.clear();
                self.scroll_drag = None;
                if let Some(window) = &self.window {
                    window.set_title(&window_title(&self.page));
                    window.request_redraw();
                }
            }
            Err(error) => {
                eprintln!("nav-viewer: reload failed: {error}; keeping current frame");
            }
        }
    }

    fn render(&mut self) {
        let (Some(window), Some(surface)) = (&self.window, &mut self.surface) else {
            return;
        };

        let size = window.inner_size();
        let (Some(width), Some(height)) =
            (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            return;
        };

        if surface.resize(width, height).is_err() {
            return;
        }

        let mut buffer = match surface.buffer_mut() {
            Ok(buffer) => buffer,
            Err(_) => return,
        };

        if self.layout.is_none() || self.layout_size != (size.width, size.height) {
            self.layout = Some(
                self.page
                    .layout_with_viewport(size.width as f32, size.height as f32),
            );
            self.layout_size = (size.width, size.height);
        }
        let layout = self.layout.as_ref().expect("layout was just built");

        let max_scroll = (layout.content_height() - size.height as f32).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);

        let areas = layout.scrollable_areas();
        for area in &areas {
            let offset = self.scroll_x.entry(area.node).or_default();
            *offset = offset.clamp(0.0, area.max_scroll_x);
        }

        let canvas = self.page.render_layout_with_scroll_offsets(
            layout,
            size.width,
            size.height,
            self.scroll_y,
            &self.scroll_x,
        );
        let pixels = canvas.pixels();
        let (chunks, _) = pixels.as_chunks::<4>();
        for (index, [r, g, b, _a]) in chunks.iter().enumerate() {
            if index >= buffer.len() {
                break;
            }
            buffer[index] = ((*r as u32) << 16) | ((*g as u32) << 8) | (*b as u32);
        }

        let _ = buffer.present();
    }
}

impl ApplicationHandler for ViewerApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let attributes = Window::default_attributes()
            .with_title(window_title(&self.page))
            .with_inner_size(PhysicalSize::new(self.initial_size.0, self.initial_size.1));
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

        self.context = Some(context);
        self.surface = Some(surface);
        self.window = Some(window);
        self.render();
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
            WindowEvent::Resized(_) => {
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let delta_x = match delta {
                    MouseScrollDelta::LineDelta(x, _) => x * 40.0,
                    MouseScrollDelta::PixelDelta(pos) => pos.x as f32,
                };
                let delta_y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * 40.0,
                    MouseScrollDelta::PixelDelta(pos) => -pos.y as f32,
                };
                let horizontal_delta = if self.modifiers.shift_key() {
                    delta_y
                } else {
                    delta_x
                };
                if horizontal_delta.abs() > 0.0 {
                    let point_y = self.cursor.1 + self.scroll_y;
                    let area = self
                        .layout
                        .as_ref()
                        .map(LayoutTree::scrollable_areas)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|area| {
                            self.cursor.0 >= area.rect.x
                                && self.cursor.0 < area.rect.x + area.rect.width
                                && point_y >= area.rect.y
                                && point_y < area.rect.y + area.rect.height
                                && area.max_scroll_x > 0.0
                        })
                        .min_by(|a, b| {
                            (a.rect.width * a.rect.height)
                                .total_cmp(&(b.rect.width * b.rect.height))
                        });
                    if let Some(area) = area {
                        let offset = self.scroll_x.entry(area.node).or_default();
                        let next = (*offset + horizontal_delta).clamp(0.0, area.max_scroll_x);
                        *offset = match area.snap_type {
                            nav_engine::ScrollSnapType::XMandatory => {
                                let directional =
                                    area.snap_points.iter().copied().filter(|point| {
                                        if horizontal_delta > 0.0 {
                                            *point > *offset + 0.5
                                        } else {
                                            *point < *offset - 0.5
                                        }
                                    });
                                if horizontal_delta > 0.0 {
                                    directional.min_by(f32::total_cmp).unwrap_or(next)
                                } else {
                                    directional.max_by(f32::total_cmp).unwrap_or(next)
                                }
                            }
                            nav_engine::ScrollSnapType::XProximity => area
                                .snap_points
                                .iter()
                                .copied()
                                .min_by(|a, b| (a - next).abs().total_cmp(&(b - next).abs()))
                                .filter(|snap| (snap - next).abs() <= 24.0)
                                .unwrap_or(next),
                            _ => next,
                        };
                    }
                } else {
                    self.scroll_y = (self.scroll_y + delta_y).max(0.0);
                }
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    return;
                }
                if !event.repeat
                    && let Key::Character(text) = &event.logical_key
                    && text.as_str().eq_ignore_ascii_case("r")
                {
                    self.reload();
                    return;
                }
                let delta = match event.logical_key {
                    Key::Named(NamedKey::F5) => {
                        if event.repeat {
                            return;
                        }
                        self.reload();
                        return;
                    }
                    Key::Named(NamedKey::ArrowDown) => 40.0,
                    Key::Named(NamedKey::ArrowUp) => -40.0,
                    Key::Named(NamedKey::PageDown) => 400.0,
                    Key::Named(NamedKey::PageUp) => -400.0,
                    Key::Named(NamedKey::Home) => {
                        self.scroll_y = 0.0;
                        if let Some(window) = &self.window {
                            window.request_redraw();
                        }
                        return;
                    }
                    Key::Named(NamedKey::End) => {
                        self.scroll_y = f32::MAX;
                        if let Some(window) = &self.window {
                            window.request_redraw();
                        }
                        return;
                    }
                    _ => 0.0,
                };
                if delta != 0.0 {
                    self.scroll_y = (self.scroll_y + delta).max(0.0);
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x as f32, position.y as f32);
                if self.scroll_drag.is_some() {
                    self.update_scroll_drag(self.cursor.0, self.cursor.1);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if button != MouseButton::Left {
                    return;
                }
                match state {
                    ElementState::Pressed => self.begin_scroll(self.cursor.0, self.cursor.1),
                    ElementState::Released => {
                        if self.scroll_drag.take().is_some() {
                            self.request_redraw();
                        }
                    }
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Result<Options, String> {
        parse_args(values.iter().map(OsString::from))
    }

    #[test]
    fn parses_defaults() {
        let options = args(&["page.html"]).expect("parsed");
        assert_eq!(options.path, PathBuf::from("page.html"));
        assert_eq!(
            (options.width, options.height),
            (DEFAULT_WIDTH, DEFAULT_HEIGHT)
        );
    }

    #[test]
    fn parses_viewport_options() {
        let options = args(&["page.html", "--width", "1280", "--height", "720"]).expect("parsed");
        assert_eq!(options.width, 1280);
        assert_eq!(options.height, 720);
    }

    #[test]
    fn rejects_invalid_viewport_options() {
        assert!(args(&["page.html", "--width", "0"]).is_err());
        assert!(args(&["page.html", "--height", "wide"]).is_err());
        assert!(args(&["page.html", "--width"]).is_err());
    }

    #[test]
    fn rejects_missing_path_and_unknown_arguments() {
        assert!(args(&[]).is_err());
        assert!(args(&["page.html", "--unknown"]).is_err());
    }

    #[test]
    fn drag_scroll_maps_thumb_travel_to_the_scroll_range() {
        // A quarter-long thumb has three quarters of the track to travel.
        assert!((drag_scroll(0.0, 75.0, 300.0, 100.0, 25.0) - 300.0).abs() < 0.001);
        assert_eq!(drag_scroll(0.0, 500.0, 300.0, 100.0, 25.0), 300.0);
        assert_eq!(drag_scroll(300.0, -500.0, 300.0, 100.0, 25.0), 0.0);
    }

    #[test]
    fn hit_testing_uses_the_rounded_track() {
        let rect = Rect {
            x: 10.0,
            y: 20.0,
            width: 30.0,
            height: 40.0,
        };
        assert!(contains(rect, 10.0, 20.0));
        assert!(contains(rect, 39.9, 59.9));
        assert!(!contains(rect, 40.0, 30.0));
        assert!(!contains(rect, 20.0, 60.0));
    }
}
