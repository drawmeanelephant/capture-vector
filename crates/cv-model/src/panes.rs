//! Shell pane layout as pure state: preferred widths, dynamic clamping and
//! the drag/assistive interaction contract. No toolkit types live here.

use crate::theme::Spacing;

/// One assistive increment of a pane grip, in points.
pub const STEP: f32 = 8.0;

/// The resizable shell panes. Rail width is shell chrome, not user-resizable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellPane {
    Nav,
    List,
    Inspector,
}

impl ShellPane {
    /// Drag-x sign that enlarges the pane. The inspector is trailing, so
    /// moving its grip left (negative x) enlarges it.
    fn drag_sign(self) -> f32 {
        match self {
            Self::Nav | Self::List => 1.0,
            Self::Inspector => -1.0,
        }
    }
}

/// Widths of the three resizable panes, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaneWidths {
    pub nav: f32,
    pub list: f32,
    pub inspector: f32,
}

impl PaneWidths {
    pub fn get(self, pane: ShellPane) -> f32 {
        match pane {
            ShellPane::Nav => self.nav,
            ShellPane::List => self.list,
            ShellPane::Inspector => self.inspector,
        }
    }

    fn set(&mut self, pane: ShellPane, width: f32) {
        match pane {
            ShellPane::Nav => self.nav = width,
            ShellPane::List => self.list = width,
            ShellPane::Inspector => self.inspector = width,
        }
    }

    fn sum(self) -> f32 {
        self.nav + self.list + self.inspector
    }
}

/// Geometry limits derived from the theme's spacing tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaneMetrics {
    pub rail_w: f32,
    pub reading_min_w: f32,
    pub nav_min_w: f32,
    pub nav_default_w: f32,
    pub nav_max_w: f32,
    pub list_min_w: f32,
    pub list_default_w: f32,
    pub list_max_w: f32,
    pub inspector_min_w: f32,
    pub inspector_default_w: f32,
    pub inspector_max_w: f32,
}

impl PaneMetrics {
    pub fn from_spacing(s: &Spacing) -> Self {
        Self {
            rail_w: s.rail_w,
            reading_min_w: s.reading_min_w,
            nav_min_w: s.nav_min_w,
            nav_default_w: s.nav_w,
            nav_max_w: s.nav_max_w,
            list_min_w: s.list_min_w,
            list_default_w: s.list_w,
            list_max_w: s.list_max_w,
            inspector_min_w: s.inspector_min_w,
            inspector_default_w: s.inspector_w,
            inspector_max_w: s.inspector_max_w,
        }
    }

    fn spec(self, pane: ShellPane) -> (f32, f32, f32) {
        match pane {
            ShellPane::Nav => (self.nav_min_w, self.nav_default_w, self.nav_max_w),
            ShellPane::List => (self.list_min_w, self.list_default_w, self.list_max_w),
            ShellPane::Inspector => (
                self.inspector_min_w,
                self.inspector_default_w,
                self.inspector_max_w,
            ),
        }
    }

    pub fn min(self, pane: ShellPane) -> f32 {
        self.spec(pane).0
    }

    pub fn default(self, pane: ShellPane) -> f32 {
        self.spec(pane).1
    }

    pub fn max(self, pane: ShellPane) -> f32 {
        self.spec(pane).2
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Drag {
    pane: ShellPane,
    start_preference: f32,
    start_rendered: f32,
    start_compressed: Option<PaneWidths>,
}

/// User-preferred pane widths plus the one active drag. Widths are stored
/// independently; fitting to a narrow window is a presentation-time clamp,
/// so widening the window restores the user's widths exactly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaneLayout {
    widths: PaneWidths,
    /// Ephemeral per-pane offsets produced by direct manipulation in a
    /// compressed viewport, normalized by compression deficit. They never
    /// rewrite `widths`, the durable wide-screen preferences, and scale
    /// smoothly to zero as compression disappears.
    compressed: Option<PaneWidths>,
    metrics: PaneMetrics,
    drag: Option<Drag>,
}

impl PaneLayout {
    pub fn new(metrics: PaneMetrics) -> Self {
        let widths = PaneWidths {
            nav: metrics.nav_default_w,
            list: metrics.list_default_w,
            inspector: metrics.inspector_default_w,
        };
        Self {
            widths,
            compressed: None,
            metrics,
            drag: None,
        }
    }

    pub fn metrics(&self) -> PaneMetrics {
        self.metrics
    }

    /// The user's stored width for `pane`, independent of the window's
    /// current adaptive fit.
    pub fn preferred(&self, pane: ShellPane) -> f32 {
        self.widths.get(pane)
    }

    fn clamp_static(&self, pane: ShellPane, width: f32) -> f32 {
        width
            .round()
            .clamp(self.metrics.min(pane), self.metrics.max(pane))
    }

    fn fixed_w(&self) -> f32 {
        // Grips overlay the pane hairlines, as system splitters do; only the
        // rail consumes layout width before the resizable panes.
        self.metrics.rail_w
    }

    /// Allocate integer widths no wider than `budget` in proportion to
    /// `weights`, using largest remainders. The sum never exceeds the
    /// whole-point budget, so the reading pane keeps the leftover point.
    fn allocate(weights: [f32; 3], budget: f32) -> [f32; 3] {
        let budget = budget.floor().max(0.0);
        if budget == 0.0 {
            return [0.0; 3];
        }
        let total: f32 = weights.iter().sum();
        if total <= 0.0 {
            return [0.0; 3];
        }
        let mut raw = [0.0; 3];
        let mut out = [0.0; 3];
        let mut used = 0.0;
        for i in 0..3 {
            raw[i] = weights[i] * budget / total;
            out[i] = raw[i].floor();
            used += out[i];
        }
        let mut remaining = (budget - used).round() as i32;
        let mut order = [0usize, 1, 2];
        order.sort_by(|&a, &b| {
            (raw[b] - out[b])
                .total_cmp(&(raw[a] - out[a]))
                .then(weights[b].total_cmp(&weights[a]))
                .then(a.cmp(&b))
        });
        for &i in &order {
            if remaining == 0 {
                break;
            }
            if weights[i] > 0.0 {
                out[i] += 1.0;
                remaining -= 1;
            }
        }
        // Largest remainders distribute at most one point per positive
        // weight; this fallback only covers floating-point roundoff.
        while remaining > 0 {
            let Some(i) = (0..3)
                .filter(|&i| weights[i] > 0.0)
                .max_by(|&a, &b| weights[a].total_cmp(&weights[b]).then(b.cmp(&a)))
            else {
                break;
            };
            out[i] += 1.0;
            remaining -= 1;
        }
        out
    }

    fn index(pane: ShellPane) -> usize {
        match pane {
            ShellPane::Nav => 0,
            ShellPane::List => 1,
            ShellPane::Inspector => 2,
        }
    }

    fn as_array(widths: PaneWidths) -> [f32; 3] {
        [widths.nav, widths.list, widths.inspector]
    }

    fn from_array(widths: [f32; 3]) -> PaneWidths {
        PaneWidths {
            nav: widths[0],
            list: widths[1],
            inspector: widths[2],
        }
    }

    fn budget(&self, viewport_w: f32) -> f32 {
        (viewport_w - self.fixed_w() - self.metrics.reading_min_w).max(0.0)
    }

    fn mins(&self, inspector_open: bool) -> [f32; 3] {
        [
            self.metrics.nav_min_w,
            self.metrics.list_min_w,
            if inspector_open {
                self.metrics.inspector_min_w
            } else {
                0.0
            },
        ]
    }

    fn durable_widths(&self, inspector_open: bool) -> PaneWidths {
        let mut preferred = self.widths;
        for pane in [ShellPane::Nav, ShellPane::List, ShellPane::Inspector] {
            let w = self.clamp_static(pane, preferred.get(pane));
            preferred.set(pane, w);
        }
        if !inspector_open {
            preferred.inspector = 0.0;
        }
        preferred
    }

    /// Fit preferred widths into the side-pane budget. Preferences win while
    /// they fit; otherwise slack over the minimums compresses proportionally.
    fn fit_widths(preferred: PaneWidths, mins: [f32; 3], budget: f32) -> PaneWidths {
        if preferred.sum() <= budget {
            return preferred;
        }
        let preferred = Self::as_array(preferred);
        let min_sum: f32 = mins.iter().sum();
        let out = if budget < min_sum {
            Self::allocate(mins, budget)
        } else {
            let slack = [
                (preferred[0] - mins[0]).max(0.0),
                (preferred[1] - mins[1]).max(0.0),
                (preferred[2] - mins[2]).max(0.0),
            ];
            let extra = Self::allocate(slack, budget - min_sum);
            [mins[0] + extra[0], mins[1] + extra[1], mins[2] + extra[2]]
        };
        Self::from_array(out)
    }

    fn preferred_widths(&self, viewport_w: f32, inspector_open: bool) -> PaneWidths {
        Self::fit_widths(
            self.durable_widths(inspector_open),
            self.mins(inspector_open),
            self.budget(viewport_w),
        )
    }

    fn maxes(&self) -> [f32; 3] {
        [
            self.metrics.nav_max_w,
            self.metrics.list_max_w,
            self.metrics.inspector_max_w,
        ]
    }

    fn adjusted_widths(
        &self,
        base: PaneWidths,
        adjustments: PaneWidths,
        deficit: f32,
        budget: f32,
        inspector_open: bool,
    ) -> PaneWidths {
        let base = Self::as_array(base);
        let mut adjustments = Self::as_array(adjustments);
        if !inspector_open {
            adjustments[2] = 0.0;
        }
        let mins = self.mins(inspector_open);
        let maxes = self.maxes();
        let mut out = [0.0; 3];
        for i in 0..3 {
            let lower = mins[i].min(base[i]);
            out[i] = (base[i] + adjustments[i] * deficit)
                .round()
                .clamp(lower, maxes[i]);
        }
        // Independent rounding may overshoot the fixed side-pane budget by a
        // point. Remove positive deviations first so reading never loses its minimum.
        let mut guard = 0;
        while out.iter().sum::<f32>() > budget && guard < 512 {
            guard += 1;
            let Some(i) = (0..3)
                .filter(|&i| out[i] > mins[i].min(base[i]))
                .max_by(|&a, &b| {
                    (out[a] - base[a])
                        .total_cmp(&(out[b] - base[b]))
                        .then(a.cmp(&b))
                })
            else {
                break;
            };
            out[i] -= 1.0;
        }
        Self::from_array(out)
    }

    /// The widths to render at `viewport_w`. Durable preferences win whenever
    /// they fit. While they do not fit, compressed interaction offsets are
    /// applied per pane relative to the adaptive baseline and scaled by the
    /// current compression deficit, so untouched panes keep restoring and all
    /// offsets release continuously to zero rather than jumping at the fit threshold.
    pub fn widths(&self, viewport_w: f32, inspector_open: bool) -> PaneWidths {
        let durable = self.durable_widths(inspector_open);
        let mins = self.mins(inspector_open);
        let budget = self.budget(viewport_w);
        let base = Self::fit_widths(durable, mins, budget);
        let deficit = durable.sum() - budget;
        if deficit <= 0.0 {
            return base;
        }
        if let Some(adjustments) = self.compressed {
            return self.adjusted_widths(base, adjustments, deficit, budget, inspector_open);
        }
        base
    }

    /// The reachable width range at this viewport. Widening may consume
    /// reading slack first and then compress other panes down to their mins.
    pub fn bounds(&self, pane: ShellPane, viewport_w: f32, inspector_open: bool) -> (f32, f32) {
        let widths = self.widths(viewport_w, inspector_open);
        let current = widths.get(pane);
        let reading_slack =
            (viewport_w - self.fixed_w() - self.metrics.reading_min_w - widths.sum()).max(0.0);
        let other_slack = [ShellPane::Nav, ShellPane::List, ShellPane::Inspector]
            .into_iter()
            .filter(|p| *p != pane)
            .map(|p| {
                if p == ShellPane::Inspector && !inspector_open {
                    0.0
                } else {
                    (widths.get(p) - self.metrics.min(p)).max(0.0)
                }
            })
            .sum::<f32>();
        let upper = self
            .metrics
            .max(pane)
            .min((current + reading_slack + other_slack).floor().max(1.0));
        let lower = self.metrics.min(pane).min(upper);
        (lower, upper)
    }

    fn clamp_dynamic(
        &self,
        pane: ShellPane,
        width: f32,
        viewport_w: f32,
        inspector_open: bool,
    ) -> f32 {
        let (min, max) = self.bounds(pane, viewport_w, inspector_open);
        width.round().clamp(min, max)
    }

    /// Begin a drag and return the rendered width it starts from.
    pub fn begin_drag(&mut self, pane: ShellPane, viewport_w: f32, inspector_open: bool) -> f32 {
        let start_rendered = self.widths(viewport_w, inspector_open).get(pane);
        self.drag = Some(Drag {
            pane,
            start_preference: self.widths.get(pane),
            start_rendered,
            start_compressed: self.compressed,
        });
        start_rendered
    }

    fn redistribute(
        &self,
        current: PaneWidths,
        base: PaneWidths,
        pane: ShellPane,
        target: f32,
        viewport_w: f32,
        inspector_open: bool,
    ) -> PaneWidths {
        let budget = self.budget(viewport_w);
        let mins = self.mins(inspector_open);
        let base = Self::as_array(base);
        let mut out = Self::as_array(current);
        let idx = Self::index(pane);
        let before = out[idx];
        out[idx] = target;
        let delta = target - before;
        if delta > 0.0 {
            let reading_slack = (budget - current.sum()).max(0.0);
            let remaining = (delta - reading_slack).max(0.0);
            let mut weights = [0.0; 3];
            for i in 0..3 {
                if i != idx {
                    weights[i] = (out[i] - mins[i]).max(0.0);
                }
            }
            let total: f32 = weights.iter().sum();
            let reductions = Self::allocate(weights, remaining.min(total));
            for i in 0..3 {
                if i != idx {
                    out[i] -= reductions[i].min((out[i] - mins[i]).max(0.0));
                }
            }
        } else if delta < 0.0 {
            let freed = -delta;
            let mut weights = [0.0; 3];
            for i in 0..3 {
                if i != idx {
                    weights[i] = (base[i] - out[i]).max(0.0);
                }
            }
            let total: f32 = weights.iter().sum();
            let additions = Self::allocate(weights, freed.min(total));
            for i in 0..3 {
                if i != idx {
                    out[i] += additions[i].min((base[i] - out[i]).max(0.0));
                }
            }
        }
        Self::from_array(out)
    }

    fn write_rendered_width(
        &mut self,
        pane: ShellPane,
        width: f32,
        viewport_w: f32,
        inspector_open: bool,
    ) -> f32 {
        let target = self.clamp_dynamic(pane, width, viewport_w, inspector_open);
        let current_widths = self.widths(viewport_w, inspector_open);
        if target == current_widths.get(pane) {
            return target;
        }
        let durable = self.durable_widths(inspector_open);
        let budget = self.budget(viewport_w);
        if durable.sum() <= budget {
            self.compressed = None;
            self.widths.set(pane, target);
            return self.widths(viewport_w, inspector_open).get(pane);
        }
        let base = Self::fit_widths(durable, self.mins(inspector_open), budget);
        let next = self.redistribute(
            current_widths,
            base,
            pane,
            target,
            viewport_w,
            inspector_open,
        );
        let deficit = durable.sum() - budget;
        let next_array = Self::as_array(next);
        let base_array = Self::as_array(base);
        let mut adjustment = [0.0; 3];
        let mut any = false;
        for i in 0..3 {
            adjustment[i] = (next_array[i] - base_array[i]) / deficit;
            any |= next_array[i] != base_array[i];
        }
        self.compressed = any.then(|| Self::from_array(adjustment));
        self.widths(viewport_w, inspector_open).get(pane)
    }

    /// Move the active drag by the pointer's cumulative x delta.
    pub fn drag_by(
        &mut self,
        pane: ShellPane,
        dx: f32,
        viewport_w: f32,
        inspector_open: bool,
    ) -> f32 {
        let drag = match self.drag {
            Some(d) if d.pane == pane => d,
            _ => {
                self.begin_drag(pane, viewport_w, inspector_open);
                self.drag.expect("begin_drag installs the drag")
            }
        };
        let raw = drag.start_rendered + pane.drag_sign() * dx;
        self.write_rendered_width(pane, raw, viewport_w, inspector_open)
    }

    /// Complete the active drag. Compressed-viewport movement remains ephemeral;
    /// uncompressed movement has already been written to the durable preference.
    pub fn end_drag(&mut self, pane: ShellPane) {
        if self.drag.is_some_and(|d| d.pane == pane) {
            self.drag = None;
        }
    }

    /// Cancel the active drag, restoring the exact durable preference and
    /// compressed interaction state at drag start.
    pub fn cancel_drag(&mut self, pane: ShellPane) {
        if let Some(d) = self.drag.filter(|d| d.pane == pane) {
            self.widths.set(pane, d.start_preference);
            self.compressed = d.start_compressed;
            self.drag = None;
        }
    }

    /// Reset one pane to the theme default, leaving the others independent.
    pub fn reset_width(&mut self, pane: ShellPane, viewport_w: f32, inspector_open: bool) {
        self.widths.set(pane, self.metrics.default(pane));
        let width = self.preferred_widths(viewport_w, inspector_open).get(pane);
        self.write_rendered_width(pane, width, viewport_w, inspector_open);
    }

    /// Set an absolute width, as assistive technology's numeric action does.
    pub fn set_width(
        &mut self,
        pane: ShellPane,
        width: f32,
        viewport_w: f32,
        inspector_open: bool,
    ) -> f32 {
        self.write_rendered_width(pane, width, viewport_w, inspector_open)
    }

    /// Move a pane by whole assistive steps of [`STEP`] points.
    pub fn step_width(
        &mut self,
        pane: ShellPane,
        steps: i32,
        viewport_w: f32,
        inspector_open: bool,
    ) -> f32 {
        let width = self.widths(viewport_w, inspector_open).get(pane) + steps as f32 * STEP;
        self.set_width(pane, width, viewport_w, inspector_open)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;

    fn layout() -> PaneLayout {
        PaneLayout::new(PaneMetrics::from_spacing(&Theme::dark().spacing))
    }

    #[test]
    fn widths_start_at_theme_defaults_and_are_independent() {
        let t = Theme::dark();
        let mut panes = layout();
        assert_eq!(panes.preferred(ShellPane::Nav), t.spacing.nav_w);
        assert_eq!(panes.preferred(ShellPane::List), t.spacing.list_w);
        assert_eq!(panes.preferred(ShellPane::Inspector), t.spacing.inspector_w);
        panes.set_width(ShellPane::List, 400.0, 1280.0, true);
        assert_eq!(panes.preferred(ShellPane::List), 400.0);
        assert_eq!(panes.preferred(ShellPane::Nav), t.spacing.nav_w);
        assert_eq!(panes.preferred(ShellPane::Inspector), t.spacing.inspector_w);
    }

    #[test]
    fn widths_clamp_statically_and_round_to_whole_points() {
        let mut panes = layout();
        let t = Theme::dark();
        assert_eq!(
            panes.set_width(ShellPane::Nav, 10_000.0, 5_000.0, true),
            t.spacing.nav_max_w
        );
        assert_eq!(panes.set_width(ShellPane::List, 281.6, 1280.0, true), 282.0);
    }

    #[test]
    fn list_drag_right_grows_and_left_shrinks_while_inspector_has_the_opposite_sign() {
        let mut panes = layout();
        let list_start = panes.begin_drag(ShellPane::List, 1280.0, true);
        let grown = panes.drag_by(ShellPane::List, 40.0, 1280.0, true);
        assert_eq!(grown, list_start + 40.0);
        let shrunk = panes.drag_by(ShellPane::List, -30.0, 1280.0, true);
        assert_eq!(shrunk, list_start - 30.0);
        panes.end_drag(ShellPane::List);

        let inspector_start = panes.begin_drag(ShellPane::Inspector, 1280.0, true);
        let grown = panes.drag_by(ShellPane::Inspector, -40.0, 1280.0, true);
        assert_eq!(grown, inspector_start + 40.0);
        let shrunk = panes.drag_by(ShellPane::Inspector, 25.0, 1280.0, true);
        assert_eq!(shrunk, inspector_start - 25.0);
    }

    #[test]
    fn drags_clamp_before_central_content_can_vanish() {
        let mut panes = layout();
        panes.begin_drag(ShellPane::List, 960.0, true);
        let width = panes.drag_by(ShellPane::List, 10_000.0, 960.0, true);
        let widths = panes.widths(960.0, true);
        let fixed = panes.metrics().rail_w;
        let reading = 960.0 - fixed - widths.sum();
        assert!(
            reading >= panes.metrics().reading_min_w - 0.5,
            "reading {reading}"
        );
        assert_eq!(width, widths.list);
    }

    #[test]
    fn cancellation_restores_the_exact_drag_start_width() {
        let mut panes = layout();
        let start = panes.begin_drag(ShellPane::Nav, 1280.0, true);
        assert_ne!(panes.drag_by(ShellPane::Nav, 37.0, 1280.0, true), start);
        panes.cancel_drag(ShellPane::Nav);
        assert_eq!(panes.preferred(ShellPane::Nav), start);
    }

    #[test]
    fn double_click_reset_and_assistive_steps_use_defaults_and_eight_points() {
        let t = Theme::dark();
        let mut panes = layout();
        panes.set_width(ShellPane::Inspector, 300.0, 1280.0, true);
        panes.reset_width(ShellPane::Inspector, 1280.0, true);
        assert_eq!(panes.preferred(ShellPane::Inspector), t.spacing.inspector_w);
        assert_eq!(
            panes.step_width(ShellPane::Inspector, 1, 1280.0, true),
            t.spacing.inspector_w + STEP
        );
        assert_eq!(
            panes.step_width(ShellPane::Inspector, -2, 1280.0, true),
            t.spacing.inspector_w - STEP
        );
    }

    #[test]
    fn compressed_drags_follow_the_rendered_width_without_inverting() {
        let mut panes = layout();
        let widths = panes.widths(960.0, true);
        assert_eq!(widths.list, 288.0);
        assert_eq!(widths.inspector, 228.0);

        let start = panes.begin_drag(ShellPane::List, 960.0, true);
        assert_eq!(start, widths.list);
        assert_eq!(panes.drag_by(ShellPane::List, 8.0, 960.0, true), 296.0);
        panes.end_drag(ShellPane::List);

        let mut panes = layout();
        let widths = panes.widths(960.0, true);
        let start = panes.begin_drag(ShellPane::Inspector, 960.0, true);
        assert_eq!(start, widths.inspector);
        assert_eq!(
            panes.drag_by(ShellPane::Inspector, -8.0, 960.0, true),
            236.0
        );
    }

    #[test]
    fn compressed_steps_and_numeric_sets_target_the_rendered_width() {
        let mut panes = layout();
        assert_eq!(panes.widths(960.0, true).list, 288.0);
        assert_eq!(panes.step_width(ShellPane::List, -1, 960.0, true), 280.0);
        assert_eq!(panes.step_width(ShellPane::List, 1, 960.0, true), 288.0);
        assert_eq!(panes.set_width(ShellPane::List, 296.0, 960.0, true), 296.0);

        let mut panes = layout();
        assert_eq!(
            panes.step_width(ShellPane::Inspector, -1, 960.0, true),
            220.0
        );
        assert_eq!(
            panes.step_width(ShellPane::Inspector, 1, 960.0, true),
            228.0
        );
    }

    #[test]
    fn compressed_steps_do_not_inflate_or_change_wide_screen_preferences() {
        let mut panes = layout();
        assert_eq!(panes.widths(1600.0, true).list, 320.0);
        assert_eq!(panes.widths(960.0, true).list, 288.0);
        assert_eq!(panes.step_width(ShellPane::List, 1, 960.0, true), 296.0);
        assert_eq!(panes.preferred(ShellPane::List), 320.0);
        assert_eq!(panes.widths(1600.0, true).list, 320.0);
        assert_eq!(panes.step_width(ShellPane::List, -1, 960.0, true), 288.0);
        assert_eq!(panes.preferred(ShellPane::List), 320.0);
        assert_eq!(panes.compressed, None);
        assert_eq!(panes.widths(1600.0, true).list, 320.0);
    }

    #[test]
    fn compressed_inspector_steps_do_not_inflate_wide_screen_preferences() {
        let mut panes = layout();
        assert_eq!(panes.widths(960.0, true).inspector, 228.0);
        assert_eq!(
            panes.step_width(ShellPane::Inspector, 1, 960.0, true),
            236.0
        );
        assert_eq!(panes.preferred(ShellPane::Inspector), 260.0);
        assert_eq!(panes.widths(1600.0, true).inspector, 260.0);
        assert_eq!(
            panes.step_width(ShellPane::Inspector, -1, 960.0, true),
            228.0
        );
        assert_eq!(panes.preferred(ShellPane::Inspector), 260.0);
    }

    #[test]
    fn completing_a_compressed_drag_keeps_durable_preferences_wide_screen_exact() {
        let mut panes = layout();
        panes.begin_drag(ShellPane::List, 960.0, true);
        assert_eq!(panes.drag_by(ShellPane::List, 8.0, 960.0, true), 296.0);
        panes.end_drag(ShellPane::List);
        assert_eq!(panes.preferred(ShellPane::List), 320.0);
        assert_eq!(panes.widths(960.0, true).list, 296.0);
        assert_eq!(panes.widths(1600.0, true).list, 320.0);
    }

    #[test]
    fn one_compressed_adjustment_does_not_freeze_untouched_panes_as_viewport_widens() {
        let mut panes = layout();
        assert_eq!(panes.step_width(ShellPane::List, 1, 960.0, true), 296.0);
        let narrow = panes.widths(960.0, true);
        assert_eq!(
            (narrow.nav, narrow.list, narrow.inspector),
            (153.0, 296.0, 223.0)
        );
        for viewport in [980.0, 1000.0, 1047.0] {
            let widths = panes.widths(viewport, true);
            assert!(
                widths.nav > narrow.nav,
                "nav frozen at {viewport}: {widths:?}"
            );
            assert!(
                widths.inspector > narrow.inspector,
                "inspector frozen at {viewport}: {widths:?}"
            );
            assert!(
                widths.list > narrow.list,
                "list did not release at {viewport}: {widths:?}"
            );
        }
        assert_eq!(panes.preferred(ShellPane::Nav), 180.0);
        assert_eq!(panes.preferred(ShellPane::List), 320.0);
        assert_eq!(panes.preferred(ShellPane::Inspector), 260.0);
    }

    #[test]
    fn compressed_adjustment_evolves_continuously_through_the_durable_fit_threshold() {
        let mut panes = layout();
        panes.step_width(ShellPane::List, 1, 960.0, true);
        let before = panes.widths(1047.0, true);
        let after = panes.widths(1048.0, true);
        for pane in [ShellPane::Nav, ShellPane::List, ShellPane::Inspector] {
            let jump = (after.get(pane) - before.get(pane)).abs();
            assert!(
                jump <= 2.0,
                "{pane:?} jumped {jump}: {before:?} -> {after:?}"
            );
        }

        let mut previous = panes.widths(960.0, true);
        for viewport in [980.0, 1000.0, 1047.0, 1048.0] {
            let widths = panes.widths(viewport, true);
            for pane in [ShellPane::Nav, ShellPane::List, ShellPane::Inspector] {
                assert!(
                    widths.get(pane) + 1.0 >= previous.get(pane),
                    "{pane:?} moved backwards at {viewport}: {previous:?} -> {widths:?}"
                );
            }
            previous = widths;
        }

        let narrowing = panes.widths(960.0, true);
        assert_eq!(narrowing.list, 296.0);
        assert_eq!(panes.widths(1600.0, true).list, 320.0);
    }

    #[test]
    fn compressed_bounds_and_limit_sets_stay_reachable_without_inverting() {
        let mut panes = layout();
        assert_eq!(panes.bounds(ShellPane::List, 960.0, true), (280.0, 302.0));
        assert_eq!(
            panes.set_width(ShellPane::List, 10_000.0, 960.0, true),
            302.0
        );
        assert_eq!(panes.set_width(ShellPane::List, 0.0, 960.0, true), 280.0);

        let mut panes = layout();
        assert_eq!(
            panes.bounds(ShellPane::Inspector, 960.0, true),
            (220.0, 242.0)
        );
        assert_eq!(
            panes.set_width(ShellPane::Inspector, 10_000.0, 960.0, true),
            242.0
        );
        assert_eq!(
            panes.set_width(ShellPane::Inspector, 0.0, 960.0, true),
            220.0
        );
    }

    #[test]
    fn a_compressed_drag_noops_at_the_real_reachable_width_limit() {
        let mut panes = layout();
        let before = panes.widths(938.0, true).list;
        assert_eq!(before, 280.0);
        panes.begin_drag(ShellPane::List, 938.0, true);
        assert_eq!(panes.drag_by(ShellPane::List, 8.0, 938.0, true), before);
        assert_eq!(panes.preferred(ShellPane::List), 320.0);
    }

    #[test]
    fn compressed_cancellation_restores_the_drag_start_preference() {
        let mut panes = layout();
        let preferred = panes.preferred(ShellPane::List);
        let rendered = panes.widths(960.0, true).list;
        panes.begin_drag(ShellPane::List, 960.0, true);
        assert_ne!(panes.drag_by(ShellPane::List, 8.0, 960.0, true), rendered);
        panes.cancel_drag(ShellPane::List);
        assert_eq!(panes.preferred(ShellPane::List), preferred);
        assert_eq!(panes.widths(960.0, true).list, rendered);
    }

    #[test]
    fn narrow_windows_fit_side_panes_without_erasing_the_reading_pane() {
        let mut panes = layout();
        panes.set_width(ShellPane::Nav, 280.0, 1600.0, true);
        panes.set_width(ShellPane::List, 520.0, 1600.0, true);
        panes.set_width(ShellPane::Inspector, 420.0, 1600.0, true);
        let widths = panes.widths(960.0, true);
        let fixed = panes.metrics().rail_w;
        let reading = 960.0 - fixed - widths.sum();
        assert!(
            reading >= panes.metrics().reading_min_w - 0.5,
            "reading {reading}, widths {widths:?}"
        );
        assert!(widths.sum() <= 960.0 - fixed - panes.metrics().reading_min_w + 0.5);
        assert!(widths.nav > 0.0 && widths.list > 0.0 && widths.inspector > 0.0);
    }

    #[test]
    fn adaptive_fit_is_not_a_destructive_preference_rewrite() {
        let mut panes = layout();
        panes.set_width(ShellPane::List, 420.0, 1600.0, true);
        assert!(panes.widths(960.0, true).list < 420.0);
        assert_eq!(panes.preferred(ShellPane::List), 420.0);
        assert_eq!(panes.widths(1600.0, true).list, 420.0);
    }
    #[test]
    fn a_closed_inspector_does_not_consume_central_width_but_keeps_its_preference() {
        let mut panes = layout();
        panes.set_width(ShellPane::Inspector, 300.0, 1600.0, true);
        let closed = panes.widths(1280.0, false);
        assert_eq!(closed.inspector, 0.0);
        assert_eq!(panes.preferred(ShellPane::Inspector), 300.0);
        let open = panes.widths(1280.0, true);
        assert_eq!(open.inspector, 300.0);
        assert!(closed.nav + closed.list < open.nav + open.list + open.inspector);
    }
}
