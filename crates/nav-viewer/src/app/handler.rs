// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::address_bar::AddressBar;
use crate::chrome::{
    Chrome, ChromeLayout, ChromeState, ChromeTarget, FrameParts, compose_frame, render_status,
};
use crate::history::History;
use crate::pages::{START_URL, error_page, start_page};
use nav_browser::{Browser, ScriptedPage};
use nav_engine::{
    Canvas, FormSubmission, InteractionState, LayoutTree, Method, NodeId, Page, Rect,
    ScrollSnapType, ScrollableArea, Scrollbar, TextEngine, Url, file_url, horizontal_scrollbar,
    parse_address, vertical_scrollbar,
};
use softbuffer::{Context, Surface};
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorIcon, Window, WindowId};

use super::state::{NavigationKind, ScrollDrag, UserEvent};
use super::support::{address_text, same_document, start_url};
use super::{LINE_SCROLL, ViewerApp, drag_scroll};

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
