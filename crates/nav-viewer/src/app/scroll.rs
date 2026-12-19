// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_engine::{
    LayoutTree, NodeId, Rect, ScrollSnapType, ScrollableArea, Scrollbar, horizontal_scrollbar,
    vertical_scrollbar,
};

use super::ViewerApp;
use super::state::{ScrollDrag, ScrollTarget, drag_scroll};

impl ViewerApp {
    pub(super) fn page_scrollbar(&self) -> Option<Scrollbar> {
        let layout = self.layout.as_ref()?;
        let (width, height) = self.viewport();
        vertical_scrollbar(
            width as f32,
            height as f32,
            layout.content_height() * self.zoom,
            self.scroll_y * self.zoom,
        )
    }

    pub(super) fn area_scrollbar(&self, area: &ScrollableArea) -> Option<Scrollbar> {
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
    pub(super) fn begin_scroll(&mut self, x: f32, y: f32) -> bool {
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

    pub(super) fn update_scroll_drag(&mut self) {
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
    pub(super) fn page_point_unclamped(&self) -> Option<(f32, f32)> {
        self.window.as_ref()?;
        let chrome = self.chrome_layout().height as f32;
        Some((self.cursor.0, self.cursor.1 - chrome))
    }

    pub(super) fn scroll_horizontally(&mut self, delta: f32) -> bool {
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
}
