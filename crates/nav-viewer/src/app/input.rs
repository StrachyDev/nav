// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::time::Instant;

use nav_engine::{InteractionState, LayoutTree, NodeId, Url};
use winit::event::{ElementState, KeyEvent, MouseButton};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::CursorIcon;

use crate::chrome::ChromeTarget;

use super::state::{NavigationKind, Target};
use super::support::{address_text, same_document};
use super::{DOUBLE_CLICK, LINE_SCROLL, ViewerApp};

impl ViewerApp {
    pub(super) fn link_under_cursor(&self) -> Option<Target> {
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
    pub(super) fn control_under_cursor(&self) -> Option<NodeId> {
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

    pub(super) fn caret_in_control(&self, node: NodeId, x: f32, _y: f32) -> Option<usize> {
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
    pub(super) fn checkable_under_cursor(&self) -> Option<NodeId> {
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
    pub(super) fn element_for_node(&self, mut node: NodeId) -> Option<NodeId> {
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
    pub(super) fn hovered_element_under_cursor(&self) -> Option<NodeId> {
        if self.cursor.1 < self.chrome_layout().height as f32 || self.scroll_drag.is_some() {
            return None;
        }
        let layout = self.layout.as_ref()?;
        let (x, y) = self.document_point()?;
        let node = layout.hit_test_at_scroll(x, y, &self.scroll_x, self.sticky_scroll())?;
        self.element_for_node(node)
    }

    pub(super) fn sync_interaction_state(&mut self) {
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
    pub(super) fn blur_form_field(&mut self) {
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
    pub(super) fn sync_form_field(&mut self) {
        let Some(node) = self.focused_control else {
            return;
        };
        let value = self.form_field.text().to_owned();
        self.page.page_mut().set_control_value(node, &value);
        self.invalidate_page();
    }

    /// Types into the focused form field, or submits its form on Enter.
    pub(super) fn form_field_key(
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
    pub(super) fn update_hover(&mut self) {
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

    pub(super) fn mouse_pressed(&mut self) {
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

    pub(super) fn mouse_released(&mut self) {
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

    pub(super) fn clipboard(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.clipboard.is_none() {
            self.clipboard = arboard::Clipboard::new().ok();
        }
        self.clipboard.as_mut()
    }

    pub(super) fn key_pressed(&mut self, event: &KeyEvent) {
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
    pub(super) fn toggle_color_scheme(&mut self) {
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

    pub(super) fn focus_address(&mut self) {
        self.address.focus_and_select_all();
        self.request_redraw();
    }

    pub(super) fn address_key(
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

    pub(super) fn page_key(&mut self, event: &KeyEvent, shift: bool) {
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

    pub(super) fn ensure_layout(&mut self, viewport: (u32, u32)) {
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
}
