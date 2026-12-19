// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::num::NonZeroU32;
use std::rc::Rc;

use nav_engine::{Canvas, LayoutTree, Url};
use softbuffer::{Context, Surface};

use super::ViewerApp;
use super::state::PaintKey;
use crate::chrome::{ChromeState, FrameParts, compose_frame, render_status};

impl ViewerApp {
    pub(super) fn paint_focused_control(&self, canvas: &mut Canvas, layout: &LayoutTree) {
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

    pub(super) fn render(&mut self) {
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
