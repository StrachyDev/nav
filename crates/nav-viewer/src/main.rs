// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::env;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

use nav_engine::{LayoutTree, Page};
use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

const USAGE: &str =
    "usage: nav-viewer <file.html>\n\nLoads a local UTF-8 HTML file and displays it in a window.";

fn main() -> ExitCode {
    let mut arguments = env::args_os().skip(1);
    let Some(path) = arguments.next() else {
        eprintln!("nav-viewer: missing file path");
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    if arguments.next().is_some() {
        eprintln!("nav-viewer: expected exactly one file path");
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }

    let path = PathBuf::from(path);
    let page = match Page::load(&path) {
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

    let mut app = ViewerApp::new(page);
    if let Err(error) = event_loop.run_app(&mut app) {
        eprintln!("nav-viewer: {error}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

struct ViewerApp {
    page: Page,
    layout: Option<LayoutTree>,
    layout_size: (u32, u32),
    window: Option<Rc<Window>>,
    context: Option<Context<Rc<Window>>>,
    surface: Option<Surface<Rc<Window>, Rc<Window>>>,
    scroll_y: f32,
    scroll_x: HashMap<nav_dom::NodeId, f32>,
    cursor: (f32, f32),
    modifiers: ModifiersState,
}

impl ViewerApp {
    fn new(page: Page) -> Self {
        Self {
            page,
            layout: None,
            layout_size: (0, 0),
            window: None,
            context: None,
            surface: None,
            scroll_y: 0.0,
            scroll_x: HashMap::new(),
            cursor: (0.0, 0.0),
            modifiers: ModifiersState::empty(),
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
            .with_title("Nav")
            .with_inner_size(PhysicalSize::new(800_u32, 600_u32));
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
                let delta = match event.logical_key {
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
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
            }
            _ => {}
        }
    }
}
