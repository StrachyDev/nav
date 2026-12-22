// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_css::{BoxSizing, Dimension, MaxHeight};

use crate::geometry::Rect;

use super::{BoxId, BoxKind, LayoutTree, UsedEdges, clamp_width};

impl LayoutTree {
    /// Computes the preferred content width of a replaced element from
    /// intrinsic size and definite CSS sizing constraints.
    ///
    /// This is used by min/max-content intrinsic measurement. Percentage
    /// min/max/width/height are not resolvable without a containing block and
    /// are therefore treated as indefinite here (CSS sizing intrinsic sizing).
    pub(super) fn replaced_intrinsic_content_width(
        &self,
        style: &nav_css::ComputedStyle,
        image: &super::ImageData,
    ) -> f32 {
        let intrinsic_w = (image.width as f32).max(1.0);
        let intrinsic_h = (image.height as f32).max(1.0);
        let edges = UsedEdges::from_style(style, 0.0);
        let extra_h = edges.horizontal_extra();
        let extra_v = edges.vertical_extra();
        let specified_w = match style.width {
            Dimension::Px(v) => Some(v),
            _ => None,
        };
        let specified_h = match style.height {
            Dimension::Px(v) => Some(v),
            _ => None,
        };
        let mut width = match specified_w {
            Some(value) => match style.box_sizing {
                BoxSizing::ContentBox => value.max(0.0),
                BoxSizing::BorderBox => (value - extra_h).max(0.0),
            },
            None => {
                if let Some(h) = specified_h {
                    let (ratio_w, ratio_h) =
                        style.aspect_ratio.unwrap_or((intrinsic_w, intrinsic_h));
                    let content_h = match style.box_sizing {
                        BoxSizing::ContentBox => h.max(0.0),
                        BoxSizing::BorderBox => (h - extra_v).max(0.0),
                    };
                    ratio_w * (content_h / ratio_h.max(1.0))
                } else {
                    intrinsic_w
                }
            }
        };
        // Only clamp definite px constraints in intrinsic sizing.
        if let Dimension::Px(min) = style.min_width {
            let min = match style.box_sizing {
                BoxSizing::ContentBox => min,
                BoxSizing::BorderBox => (min - extra_h).max(0.0),
            };
            width = width.max(min.max(0.0));
        }
        if let Dimension::Px(max) = style.max_width {
            let max = match style.box_sizing {
                BoxSizing::ContentBox => max,
                BoxSizing::BorderBox => (max - extra_h).max(0.0),
            };
            width = width.min(max.max(0.0));
        }
        width.max(0.0)
    }

    /// Resolves the used content size of a replaced element.
    ///
    /// Central replaced sizing path (CSS Images/Sizing): intrinsic size +
    /// specified size + min/max constraints + aspect ratio transfer + containing
    /// block resolution. `inline` controls auto-width behavior for
    /// non-specified inline replaced elements (they use intrinsic width instead
    /// of being capped by available width, matching current inline layout).
    ///
    /// `forced_content_width/height` are definite content-box sizes supplied by
    /// the formatting context (e.g. flex/grid definite main size). They take
    /// precedence over style width/height and are treated as definite, which
    /// matters when transferring max-height/max-width constraints.
    fn replaced_content_size(
        &self,
        style: &nav_css::ComputedStyle,
        image: &super::ImageData,
        containing: Rect,
        inline: bool,
        forced_content_width: Option<f32>,
        forced_content_height: Option<f32>,
    ) -> (f32, f32) {
        let intrinsic_w = (image.width as f32).max(1.0);
        let intrinsic_h = (image.height as f32).max(1.0);
        let edges = UsedEdges::from_style(style, containing.width);
        let extra_h = edges.horizontal_extra();
        let extra_v = edges.vertical_extra();
        let available = (containing.width - edges.margin.horizontal()).max(0.0);
        let content_available = (available - extra_h).max(0.0);
        let specified_w = forced_content_width.or_else(|| style.width.resolve(containing.width));
        let specified_h = forced_content_height.or_else(|| match style.height {
            // Percentage heights need a definite containing-block height; the
            // layout currently treats it as indefinite in this path.
            // TODO(spec/css-sizing): resolve % height when containing block height
            // is definite (P0 containing block model). Requires plumbing a
            // "definite/indefinite" containing-block height flag through layout.
            Dimension::Percent(_) | Dimension::Calc(_) | Dimension::Math { .. } => None,
            _ => style.height.resolve(containing.height),
        });
        let mut width = match specified_w {
            Some(value) => {
                if forced_content_width.is_some() {
                    value.max(0.0)
                } else {
                    match style.box_sizing {
                        BoxSizing::ContentBox => value.max(0.0),
                        BoxSizing::BorderBox => (value - extra_h).max(0.0),
                    }
                }
            }
            None => {
                if inline {
                    intrinsic_w
                } else {
                    intrinsic_w.min(content_available).max(0.0)
                }
            }
        };
        let (ratio_w, ratio_h) = style.aspect_ratio.unwrap_or((intrinsic_w, intrinsic_h));
        let mut height = match specified_h {
            Some(value) => {
                if forced_content_height.is_some() {
                    value.max(0.0)
                } else {
                    match style.box_sizing {
                        BoxSizing::ContentBox => value.max(0.0),
                        BoxSizing::BorderBox => (value - extra_v).max(0.0),
                    }
                }
            }
            None => ratio_h * (width / ratio_w.max(1.0)),
        };
        if specified_w.is_none() && specified_h.is_some() {
            width = ratio_w * (height / ratio_h.max(1.0));
            if !inline {
                width = width.min(content_available);
                height = ratio_h * (width / ratio_w.max(1.0));
            }
        }

        width = clamp_width(style, width, containing.width, extra_h);
        let height_is_definite = specified_h.is_some();
        if !height_is_definite {
            height = ratio_h * (width / ratio_w.max(1.0));
        }
        let max_height = match style.max_height {
            MaxHeight::None => None,
            MaxHeight::Px(value) => Some(value),
            MaxHeight::Vh(percent) => Some(self.viewport_height * percent / 100.0),
        };
        if let Some(max_height) = max_height.filter(|limit| height > *limit && height > 0.0) {
            let scale = max_height / height;
            // Per CSS sizing, a definite max-height clamps the used height. The
            // width is only re-resolved through the aspect ratio when width was
            // not definite; a definite width (style or formatting-context) keeps
            // its value.
            height = max_height;
            if specified_w.is_none() {
                width *= scale;
            } else if !height_is_definite {
                // Width is definite, height was derived from ratio: keep width,
                // height already clamped.
            } else {
                // Both definite: clamp height only.
            }
        }
        (width.max(0.0), height.max(0.0))
    }

    /// Lays out a replaced element box at `y` within `containing`.
    ///
    /// This is the single layout entry point for replaced sizing/positioning.
    pub(super) fn layout_replaced(
        &mut self,
        box_id: BoxId,
        containing: Rect,
        y: f32,
        inline: bool,
    ) {
        self.layout_replaced_with_forced_content_size(box_id, containing, y, inline, None, None);
    }

    /// Lays out a replaced element with optional formatting-context-definite
    /// content sizes. This keeps replaced sizing centralized while allowing
    /// flex/grid to supply a definite main/cross size without post-hoc tweaks.
    pub(super) fn layout_replaced_with_forced_content_size(
        &mut self,
        box_id: BoxId,
        containing: Rect,
        y: f32,
        inline: bool,
        forced_content_width: Option<f32>,
        forced_content_height: Option<f32>,
    ) {
        let (style, image) = {
            let b = &self.boxes[box_id.index()];
            let image = match &b.kind {
                BoxKind::Image(image) => image.clone(),
                _ => return,
            };
            (b.style.clone(), image)
        };
        let edges = UsedEdges::from_style(&style, containing.width);
        let (width, height) = self.replaced_content_size(
            &style,
            &image,
            containing,
            inline,
            forced_content_width,
            forced_content_height,
        );

        let b = &mut self.boxes[box_id.index()];
        b.content.width = width;
        b.content.height = height;
        b.padding = edges.padding;
        b.border = edges.border;
        b.margin = edges.margin;
        b.content.x = containing.x + edges.margin.left + edges.border.left + edges.padding.left;
        b.content.y = y + edges.margin.top + edges.border.top + edges.padding.top;
    }
}
