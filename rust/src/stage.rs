//! Pure Stage policy ported from `src/stage_logic.hpp` and `src/stage_logic.cpp`.
//! Rectangles are logical pixels. Compositor ownership, rendering and input
//! side effects are left to callers; the functions here model their geometry
//! and decisions, not the complete Stage lifecycle in SPECS.md.

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    fn right(self) -> f64 {
        self.x + self.width
    }
    fn bottom(self) -> f64 {
        self.y + self.height
    }
    fn center(self) -> (f64, f64) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }
}

fn sane(value: f64, fallback: f64) -> f64 {
    if value.is_finite() { value } else { fallback }
}

// C++ normalize/layout/tileLayout: fit against the narrowed desktop aspect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub min_width: f64,
    /// Nonpositive selects one fifth of the output's logical width.
    pub max_width: f64,
    pub padding: f64,
    pub card_gap: f64,
    pub desktop_gap: f64,
    pub padding_top: f64,
    pub padding_right: f64,
    pub padding_bottom: f64,
    pub even_spacing: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            min_width: 120.0,
            max_width: 0.0,
            padding: 12.0,
            card_gap: 12.0,
            desktop_gap: 12.0,
            padding_top: -1.0,
            padding_right: -1.0,
            padding_bottom: -1.0,
            even_spacing: false,
        }
    }
}

pub fn normalize(mut settings: Settings) -> Settings {
    settings.min_width = sane(settings.min_width, 120.0).max(8.0);
    let max = sane(settings.max_width, 0.0);
    settings.max_width = if max <= 0.0 {
        0.0
    } else {
        max.max(settings.min_width)
    };
    settings.padding = sane(settings.padding, 12.0).max(0.0);
    let padding = settings.padding;
    let side = |value| {
        if value < 0.0 {
            padding
        } else {
            sane(value, padding).max(0.0)
        }
    };
    settings.padding_top = side(settings.padding_top);
    settings.padding_right = side(settings.padding_right);
    settings.padding_bottom = side(settings.padding_bottom);
    settings.card_gap = sane(settings.card_gap, 12.0).max(0.0);
    settings.desktop_gap = sane(settings.desktop_gap, 12.0).max(0.0);
    settings
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Geometry {
    pub card_width: f64,
    pub card_height: f64,
    pub band_width: f64,
    pub reservation: f64,
    pub desktop_width: f64,
    pub height: f64,
    pub padding: f64,
    pub padding_top: f64,
    pub padding_bottom: f64,
    pub card_gap: f64,
    pub max_scroll: f64,
    pub count: usize,
}

impl Geometry {
    pub fn enabled(self) -> bool {
        self.count != 0 && self.reservation > 0.0
    }

    pub fn clamp_scroll(self, scroll: f64) -> f64 {
        sane(scroll, 0.0).clamp(0.0, self.max_scroll)
    }

    pub fn card_top(self, index: usize, scroll: f64) -> f64 {
        self.padding_top + index as f64 * (self.card_height + self.card_gap)
            - self.clamp_scroll(scroll)
    }

    pub fn reveal(self, index: usize, scroll: f64) -> f64 {
        let scroll = self.clamp_scroll(scroll);
        if index >= self.count {
            return scroll;
        }
        let top = self.card_top(index, scroll);
        if top < self.padding_top {
            self.clamp_scroll(scroll + top - self.padding_top)
        } else if top + self.card_height > self.height - self.padding_bottom {
            self.clamp_scroll(scroll + top + self.card_height - self.height + self.padding_bottom)
        } else {
            scroll
        }
    }

    /// Strict card hit for interactions that must not include padding or gaps.
    pub fn hit(self, x: f64, y: f64, scroll: f64) -> Option<usize> {
        if !self.enabled()
            || !x.is_finite()
            || !y.is_finite()
            || x < self.padding
            || x >= self.padding + self.card_width
            || y < self.padding_top
            || y >= self.height - self.padding_bottom
        {
            return None;
        }
        let relative = y + self.clamp_scroll(scroll) - self.padding_top;
        let stride = self.card_height + self.card_gap;
        if relative < 0.0 || stride <= 0.0 {
            return None;
        }
        let index = (relative / stride) as usize;
        (index < self.count && relative - (index as f64) * stride < self.card_height)
            .then_some(index)
    }
}

pub fn layout(
    width: f64,
    height: f64,
    count: usize,
    settings: Settings,
    frozen_card_width: Option<f64>,
    output_width: f64,
) -> Geometry {
    let mut g = Geometry {
        desktop_width: sane(width, 0.0).max(0.0),
        height: sane(height, 0.0).max(0.0),
        ..Geometry::default()
    };
    let s = normalize(settings);
    let available_width = width - s.padding - s.padding_right - s.desktop_gap;
    let maximum = if s.max_width > 0.0 {
        s.max_width
    } else {
        (if output_width > 0.0 {
            output_width
        } else {
            width
        }) / 5.0
    };
    let upper = maximum.min(available_width - 64.0);
    if count == 0
        || !width.is_finite()
        || !height.is_finite()
        || upper < 8.0
        || height <= s.padding_top + s.padding_bottom + 8.0
    {
        return g;
    }
    let lower = s.min_width.min(upper);
    let gaps = (count - 1) as f64;
    let available = height - s.padding_top - s.padding_bottom - gaps * s.card_gap;
    let fit = if available > 0.0 {
        available * available_width / (count as f64 * height + available)
    } else {
        lower
    };
    g.card_width = frozen_card_width
        .map_or(fit, |w| sane(w, fit))
        .clamp(lower, upper);
    g.band_width = g.card_width + s.padding + s.padding_right;
    g.reservation = g.band_width + s.desktop_gap;
    g.desktop_width = width - g.reservation;
    g.card_height = g.card_width * height / g.desktop_width;
    g.padding = s.padding;
    g.padding_top = s.padding_top;
    g.padding_bottom = s.padding_bottom;
    g.card_gap = s.card_gap;
    g.count = count;
    let leftover = height - s.padding_top - s.padding_bottom - count as f64 * g.card_height;
    if s.even_spacing && count > 1 && leftover > 0.0 {
        g.card_gap = s.card_gap.max(leftover / gaps);
    }
    g.max_scroll =
        (count as f64 * g.card_height + gaps * s.card_gap + s.padding_top + s.padding_bottom
            - height)
            .max(0.0);
    g
}

/// The longest tile stack (`reference_count`) determines the shared scale.
pub fn tile_layout(
    output_width: f64,
    output_height: f64,
    tile_width: f64,
    tile_count: usize,
    card_count: usize,
    reference_count: usize,
    settings: Settings,
) -> Geometry {
    if ![output_width, output_height, tile_width]
        .iter()
        .all(|v| v.is_finite() && *v > 0.0)
        || tile_count == 0
    {
        return Geometry::default();
    }
    let n = tile_count as f64;
    let mut s = normalize(settings);
    let padding_limit = output_width / tile_count.wrapping_mul(20) as f64;
    s.padding = s.padding.min(padding_limit);
    s.padding_right = s.padding_right.min(padding_limit);
    let padding = n * (s.padding + s.padding_right);
    let limit = output_width * 0.5 - padding - s.desktop_gap;
    if limit < tile_count.wrapping_mul(8) as f64 {
        return Geometry::default();
    }
    let maximum = (if s.max_width > 0.0 {
        s.max_width
    } else {
        output_width / 5.0
    })
    .min(limit);
    let minimum = s.min_width.max(8.0 * n).min(maximum);
    let reference = reference_count.max(1);
    let count = reference as f64;
    let gaps = (reference - 1) as f64;
    let available = (output_height - s.padding_top - s.padding_bottom - gaps * s.card_gap).max(0.0);
    let fit =
        available * (output_width - padding - s.desktop_gap) / (count * output_height + available);
    let total_width = fit.clamp(minimum, maximum);
    let card_width = tile_width * (total_width / output_width);
    s.min_width = card_width;
    s.max_width = card_width;
    let mut g = layout(
        output_width,
        output_height,
        card_count.max(1),
        s,
        None,
        output_width,
    );
    if !g.enabled() {
        return g;
    }
    g.card_width = card_width;
    g.band_width = card_width + s.padding + s.padding_right;
    g.reservation = g.band_width + s.desktop_gap;
    g.desktop_width = if reference_count != 0 {
        output_width - total_width - padding - s.desktop_gap
    } else {
        output_width
    };
    g.card_height = total_width * output_height / g.desktop_width;
    g.count = card_count;
    g.card_gap = s.card_gap;
    if s.even_spacing && count > 1.0 {
        g.card_gap = s
            .card_gap
            .max((output_height - s.padding_top - s.padding_bottom - count * g.card_height) / gaps);
    }
    g.max_scroll = if card_count == 0 {
        0.0
    } else {
        (card_count as f64 * g.card_height
            + (card_count - 1) as f64 * g.card_gap
            + s.padding_top
            + s.padding_bottom
            - output_height)
            .max(0.0)
    };
    g
}

/// C++ `activationCardAt`: click padding/gaps select the nearest visible card.
/// Reverse paint order breaks ties; strict drop hits instead use `Geometry::hit`.
pub fn activation_card_at(cards: &[Rect], clip: Rect, x: f64, y: f64) -> Option<usize> {
    if x < clip.x || x >= clip.right() || y < clip.y || y >= clip.bottom() {
        return None;
    }
    let mut best = None;
    let mut distance = f64::INFINITY;
    for (i, card) in cards.iter().enumerate().rev() {
        let top = card.y.max(clip.y);
        let bottom = card.bottom().min(clip.bottom());
        if card.width <= 0.0 || bottom <= top {
            continue;
        }
        let d = (top - y).max(y - bottom).max(0.0);
        if d < distance {
            distance = d;
            best = Some(i);
        }
    }
    best
}

/// C++ `reservedWorkArea`: layout coordinates, with native scrolling owning the range.
pub fn reserved_work_area(mut area: Rect, reservation: f64, progress: f64, right: bool) -> Rect {
    let amount = reserved_amount(area.width, reservation, progress);
    if !right {
        area.x += amount;
    }
    area.width -= amount;
    area
}

fn reserved_amount(width: f64, reservation: f64, progress: f64) -> f64 {
    let amount = reservation * progress.clamp(0.0, 1.0);
    // std::max(0, value) keeps its first operand for NaN and signed zero.
    let amount = if amount > 0.0 { amount } else { 0.0 };
    amount.min((width - 1.0).max(0.0))
}

pub fn sidebar_area(base: Rect, geometry: Geometry, right: bool) -> Rect {
    let x = if right {
        base.right() - geometry.band_width
    } else {
        base.x
    };
    Rect::new(x, base.y, geometry.band_width, base.height)
}

pub fn desktop_area(base: Rect, geometry: Geometry, right: bool) -> Rect {
    let x = if right {
        base.x
    } else {
        base.x + geometry.reservation
    };
    Rect::new(x, base.y, geometry.desktop_width, base.height)
}

/// C++ `nativeTileClip`: keep output-height decorations while clipping the seam.
pub fn native_tile_clip(tile: Rect, desktop: Rect) -> Rect {
    // Match std::max/min's first-operand behavior for NaN and signed zero.
    let left = if tile.x < desktop.x {
        desktop.x
    } else {
        tile.x
    };
    let right = if desktop.right() < tile.right() {
        desktop.right()
    } else {
        tile.right()
    };
    Rect::new(left, tile.y, (right - left).max(0.0), tile.height)
}

pub fn desktop_input_position(output: Rect, mapped: Rect, x: f64, y: f64) -> (f64, f64) {
    (
        output.x + (x - mapped.x) * output.width / mapped.width.max(1.0),
        output.y + (y - mapped.y) * output.height / mapped.height.max(1.0),
    )
}

pub fn visibility_desktop(base: Rect, stage_desktop: Rect, progress: f64) -> Rect {
    let p = progress.clamp(0.0, 1.0);
    Rect::new(
        mix(base.x, stage_desktop.x, p),
        base.y,
        mix(base.width, stage_desktop.width, p),
        base.height,
    )
}

pub fn visibility_gesture_progress(start: f64, displacement: f64, distance: f64) -> f64 {
    (start + displacement / distance.max(1.0)).clamp(0.0, 1.0)
}

// C++ scrolling tape policy (ST-06): fit only horizontal multi-column tapes.
pub const fn push_scrolling_tape(
    scrolling: bool,
    horizontal: bool,
    columns: usize,
    fullscreen: bool,
) -> bool {
    scrolling && horizontal && !fullscreen && columns > 1
}

pub fn pushed_column_scale(area_width: f64, reservation: f64, progress: f64) -> f64 {
    if area_width <= 1.0 {
        1.0
    } else {
        (area_width - reserved_amount(area_width, reservation, progress)) / area_width
    }
}

pub fn pushed_column_fraction(native: f64, scale: f64) -> f64 {
    let fraction = native / scale;
    // std::min(1, fraction) returns 1 for an unordered fraction.
    if fraction < 1.0 { fraction } else { 1.0 }
}

const FRACTION_EPSILON: f64 = 1e-6;

pub fn native_column_fraction(written: f64, scale: f64) -> f64 {
    if written >= 1.0 - FRACTION_EPSILON {
        1.0
    } else {
        written * scale
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill {
    pub written_before_fill: f64,
    pub native_before_fill: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnFraction {
    pub native: f64,
    pub written: f64,
    pub scale: f64,
    pub fill: Option<Fill>,
}

/// C++ `foreignColumnNative`: restore the saved native fraction even if the
/// reservation changed during maximize. The caller owns `written` and `scale`.
pub fn foreign_column_native(mut state: ColumnFraction, current: f64) -> ColumnFraction {
    if (current - state.written).abs() <= FRACTION_EPSILON {
        return state;
    }
    if let Some(fill) = state.fill {
        if (current - fill.written_before_fill).abs() <= FRACTION_EPSILON {
            state.native = fill.native_before_fill;
            state.fill = None;
            return state;
        }
    } else if current >= 1.0 - FRACTION_EPSILON {
        state.fill = Some(Fill {
            written_before_fill: state.written,
            native_before_fill: state.native,
        });
    }
    state.native = native_column_fraction(current, state.scale);
    state
}

// C++ overviewRenderOwner/overviewSidebarSlides/coversStrip (ST-07).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverviewPhase {
    Inactive,
    Active,
    Releasing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverviewRenderOwner {
    Stage,
    Overview,
    PreparedStage,
}

/// A zero-progress Overview gesture still owns rendering until release.
pub const fn overview_render_owner(phase: OverviewPhase, prepared: bool) -> OverviewRenderOwner {
    match phase {
        OverviewPhase::Inactive => OverviewRenderOwner::Stage,
        OverviewPhase::Releasing if prepared => OverviewRenderOwner::PreparedStage,
        _ => OverviewRenderOwner::Overview,
    }
}

pub const fn overview_sidebar_slides(only_active_workspace: bool, phase: OverviewPhase) -> bool {
    only_active_workspace && matches!(phase, OverviewPhase::Active)
}

pub fn overview_transition_progress(start: f64, current: f64, opening: bool) -> f64 {
    let distance = if opening { 1.0 - start } else { start };
    if distance > 1e-9 {
        let traveled = if opening {
            current - start
        } else {
            start - current
        };
        (traveled / distance).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoverMode {
    None,
    Maximized,
    Fullscreen,
}

pub const fn covers_strip(mode: CoverMode, maximize_cover: bool) -> bool {
    matches!(mode, CoverMode::Fullscreen)
        || (maximize_cover && matches!(mode, CoverMode::Maximized))
}

pub const fn desktop_edge_applies(
    pinned: bool,
    floating: bool,
    scrolling: bool,
    special: bool,
    fullscreen: bool,
) -> bool {
    !pinned && !special && !fullscreen && (floating || scrolling)
}

fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

pub fn transition_progress(elapsed: f64, duration: f64) -> f64 {
    if duration <= 0.0 {
        return 1.0;
    }
    let t = sane(elapsed / duration, 1.0).clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// C++ `transitionBox`: growing windows ease size and position together.
pub fn transition_box(from: Rect, to: Rect, progress: f64) -> Rect {
    let p = sane(progress, 1.0).clamp(0.0, 1.0);
    let scale = transition_progress(p, 1.0);
    let position = if to.width > from.width || to.height > from.height {
        scale
    } else {
        p * p * (3.0 - 2.0 * p)
    };
    let width = mix(from.width, to.width, scale);
    let height = mix(from.height, to.height, scale);
    let x =
        from.x + from.width / 2.0 + (to.x + to.width / 2.0 - from.x - from.width / 2.0) * position;
    let y = from.y
        + from.height / 2.0
        + (to.y + to.height / 2.0 - from.y - from.height / 2.0) * position;
    Rect::new(x - width / 2.0, y - height / 2.0, width, height)
}

pub fn transition_box_within(from: Rect, to: Rect, progress: f64, bounds: Rect) -> Rect {
    if bounds.width <= 0.0 || bounds.height <= 0.0 {
        return Rect::new(bounds.x, bounds.y, 0.0, 0.0);
    }
    let fit_within = |mut rect: Rect| {
        let fit = 1.0_f64
            .min(bounds.width / rect.width.max(1.0))
            .min(bounds.height / rect.height.max(1.0));
        let (x, y) = rect.center();
        rect.width *= fit;
        rect.height *= fit;
        // Comparison-based clamp preserves a NaN value and cannot panic if
        // rounding (or malformed geometry) pushes an upper bound below its floor.
        let clamp = |v, lo, hi| {
            if v < lo {
                lo
            } else if hi < v {
                hi
            } else {
                v
            }
        };
        rect.x = clamp(x - rect.width / 2.0, bounds.x, bounds.right() - rect.width);
        rect.y = clamp(
            y - rect.height / 2.0,
            bounds.y,
            bounds.bottom() - rect.height,
        );
        rect
    };
    if to.width > from.width || to.height > from.height {
        let a = fit_within(from);
        let b = fit_within(to);
        let p = transition_progress(progress, 1.0);
        Rect::new(
            mix(a.x, b.x, p),
            mix(a.y, b.y, p),
            mix(a.width, b.width, p),
            mix(a.height, b.height, p),
        )
    } else {
        fit_within(transition_box(from, to, progress))
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeViewport {
    pub bounds: Rect,
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
    // Passed through unchanged by edge transfers; newly constructed masks reset them.
    fixed_outer_x: f64,
    fixed_outer_edge: u8,
    reveal_decorations: u8,
}

pub fn edge_viewport(bounds: Rect, left: f64, right: f64, top: f64, bottom: f64) -> EdgeViewport {
    fn pair(a: f64, b: f64, length: f64) -> (f64, f64) {
        let length = sane(length, 0.0).max(0.0);
        let a = sane(a, 0.0).clamp(0.0, length);
        let b = sane(b, 0.0).clamp(0.0, length);
        if a + b > length {
            let scale = length / (a + b);
            (a * scale, b * scale)
        } else {
            (a, b)
        }
    }
    let (left, right) = pair(left, right, bounds.width);
    let (top, bottom) = pair(top, bottom, bounds.height);
    EdgeViewport {
        bounds,
        left,
        right,
        top,
        bottom,
        fixed_outer_x: 0.0,
        fixed_outer_edge: 0,
        reveal_decorations: 0,
    }
}

pub fn desktop_edge_viewport(bounds: Rect, width: f64, right: bool, tiled: bool) -> EdgeViewport {
    edge_viewport(
        bounds,
        if tiled || !right { width } else { 0.0 },
        if tiled || right { width } else { 0.0 },
        0.0,
        0.0,
    )
}

/// C++ `edgeOpacity`: zero-width effects still impose the same hard clip.
pub fn edge_opacity(viewport: EdgeViewport, x: f64, y: f64) -> f64 {
    let b = viewport.bounds;
    if x < b.x || x >= b.right() || y < b.y || y >= b.bottom() || b.width <= 0.0 || b.height <= 0.0
    {
        return 0.0;
    }
    let fade = |distance, width| {
        if width <= 0.0 {
            return 1.0;
        }
        let t = f64::clamp(2.0 * distance / width, 0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    fade(x - b.x, viewport.left)
        .min(fade(b.right() - x, viewport.right))
        .min(fade(y - b.y, viewport.top))
        .min(fade(b.bottom() - y, viewport.bottom))
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollingFlightFrame {
    pub window: Rect,
    pub viewport: EdgeViewport,
}

/// C++ `scrollingFlightFrame`: interpolate in viewport-relative coordinates,
/// preserving offscreen endpoints instead of forcing windows into the clip.
pub fn scrolling_flight_frame(
    from: Rect,
    to: Rect,
    a: EdgeViewport,
    b: EdgeViewport,
    progress: f64,
) -> ScrollingFlightFrame {
    let p = transition_progress(progress, 1.0);
    let lerp = |a, b| mix(a, b, p);
    let av = a.bounds;
    let bv = b.bounds;
    let view = Rect::new(
        lerp(av.x, bv.x),
        lerp(av.y, bv.y),
        lerp(av.width, bv.width),
        lerp(av.height, bv.height),
    );
    let viewport = edge_viewport(
        view,
        lerp(a.left, b.left),
        lerp(a.right, b.right),
        lerp(a.top, b.top),
        lerp(a.bottom, b.bottom),
    );
    let window = if av.width <= 0.0 || av.height <= 0.0 || bv.width <= 0.0 || bv.height <= 0.0 {
        Rect::new(view.x, view.y, 0.0, 0.0)
    } else {
        Rect::new(
            view.x + lerp((from.x - av.x) / av.width, (to.x - bv.x) / bv.width) * view.width,
            view.y + lerp((from.y - av.y) / av.height, (to.y - bv.y) / bv.height) * view.height,
            lerp(from.width / av.width, to.width / bv.width) * view.width,
            lerp(from.height / av.height, to.height / bv.height) * view.height,
        )
    };
    ScrollingFlightFrame { window, viewport }
}

/// C++ `edgeTransferFrame`: leave the source clip before entering the
/// destination clip; change size at the hidden midpoint.
pub fn edge_transfer_frame(
    from: Rect,
    to: Rect,
    a: EdgeViewport,
    b: EdgeViewport,
    progress: f64,
) -> ScrollingFlightFrame {
    let p = sane(progress, 1.0).clamp(0.0, 1.0);
    let av = a.bounds;
    let bv = b.bounds;
    if [
        (av.x, bv.x),
        (av.y, bv.y),
        (av.width, bv.width),
        (av.height, bv.height),
    ]
    .iter()
    .all(|&(a, b)| (a - b).abs() < 0.01)
    {
        return ScrollingFlightFrame {
            window: transition_box(from, to, p),
            viewport: b,
        };
    }
    let entering = p >= 0.5;
    let (endpoint, viewport) = if entering { (to, b) } else { (from, a) };
    let view = viewport.bounds;
    if endpoint.right() <= view.x
        || endpoint.x >= view.right()
        || endpoint.bottom() <= view.y
        || endpoint.y >= view.bottom()
    {
        return ScrollingFlightFrame {
            window: endpoint,
            viewport,
        };
    }
    let (ax, ay) = av.center();
    let (bx, by) = bv.center();
    let toward_start = |a, b| if entering { a < b } else { b < a };
    let mut hidden = endpoint;
    if (ax - bx).abs() > 0.01 {
        hidden.x = if toward_start(ax, bx) {
            view.x - endpoint.width
        } else {
            view.right()
        };
    } else {
        hidden.y = if toward_start(ay, by) {
            view.y - endpoint.height
        } else {
            view.bottom()
        };
    }
    let window = if entering {
        transition_box(hidden, endpoint, (p - 0.5) * 2.0)
    } else {
        transition_box(endpoint, hidden, p * 2.0)
    };
    ScrollingFlightFrame { window, viewport }
}

// Keep Stage's private bridge here rather than extending the shared FFI module.
mod bridge {
    use super::*;

    #[repr(C)]
    pub struct ColumnFractionPod {
        native: f64,
        written: f64,
        scale: f64,
        written_before_fill: f64,
        native_before_fill: f64,
        has_fill: u8,
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_visibility_gesture_progress(
        start: f64,
        displacement: f64,
        distance: f64,
    ) -> f64 {
        visibility_gesture_progress(start, displacement, distance)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_overview_render_owner(phase: u8, prepared: u8) -> u8 {
        let phase = match phase {
            0 => OverviewPhase::Inactive,
            2 => OverviewPhase::Releasing,
            _ => OverviewPhase::Active,
        };
        match overview_render_owner(phase, prepared != 0) {
            OverviewRenderOwner::Stage => 0,
            OverviewRenderOwner::Overview => 1,
            OverviewRenderOwner::PreparedStage => 2,
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_reserved_work_area(
        area: Rect,
        reservation: f64,
        progress: f64,
        right: u8,
    ) -> Rect {
        reserved_work_area(area, reservation, progress, right != 0)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_pushed_column_scale(
        width: f64,
        reservation: f64,
        progress: f64,
    ) -> f64 {
        pushed_column_scale(width, reservation, progress)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_pushed_column_fraction(native: f64, scale: f64) -> f64 {
        pushed_column_fraction(native, scale)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_native_column_fraction(written: f64, scale: f64) -> f64 {
        native_column_fraction(written, scale)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_foreign_column_native(
        state: ColumnFractionPod,
        current: f64,
    ) -> ColumnFractionPod {
        let state = foreign_column_native(
            ColumnFraction {
                native: state.native,
                written: state.written,
                scale: state.scale,
                fill: (state.has_fill != 0).then_some(Fill {
                    written_before_fill: state.written_before_fill,
                    native_before_fill: state.native_before_fill,
                }),
            },
            current,
        );
        let fill = state.fill.unwrap_or(Fill {
            written_before_fill: 0.0,
            native_before_fill: 0.0,
        });
        ColumnFractionPod {
            native: state.native,
            written: state.written,
            scale: state.scale,
            written_before_fill: fill.written_before_fill,
            native_before_fill: fill.native_before_fill,
            has_fill: u8::from(state.fill.is_some()),
        }
    }

    #[cfg(test)]
    #[test]
    fn scrolling_fill_pod_restores_saved_fraction_after_scale_change() {
        let mut state = hymission_rust_stage_foreign_column_native(
            ColumnFractionPod {
                native: 0.5,
                written: 0.625,
                scale: 0.8,
                written_before_fill: 0.0,
                native_before_fill: 0.0,
                has_fill: 0,
            },
            1.0 - 0.5e-6,
        );
        assert_eq!(state.has_fill, 1);
        assert_eq!(state.native, 1.0);
        state.written = 1.0;
        state.scale = 0.6;
        let state = hymission_rust_stage_foreign_column_native(state, 0.625 + 0.5e-6);
        assert_eq!(state.native, 0.5);
        assert_eq!(state.has_fill, 0);
        assert_eq!(state.written, 1.0);
        assert_eq!(state.scale, 0.6);
    }

    #[repr(C)]
    pub struct SettingsPod {
        min_width: f64,
        max_width: f64,
        padding: f64,
        card_gap: f64,
        desktop_gap: f64,
        padding_top: f64,
        padding_right: f64,
        padding_bottom: f64,
        even_spacing: u8,
    }

    impl From<SettingsPod> for Settings {
        fn from(s: SettingsPod) -> Self {
            Self {
                min_width: s.min_width,
                max_width: s.max_width,
                padding: s.padding,
                card_gap: s.card_gap,
                desktop_gap: s.desktop_gap,
                padding_top: s.padding_top,
                padding_right: s.padding_right,
                padding_bottom: s.padding_bottom,
                even_spacing: s.even_spacing != 0,
            }
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_layout(
        width: f64,
        height: f64,
        count: usize,
        settings: SettingsPod,
        frozen: u8,
        frozen_width: f64,
        output_width: f64,
    ) -> Geometry {
        layout(
            width,
            height,
            count,
            settings.into(),
            (frozen != 0).then_some(frozen_width),
            output_width,
        )
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_tile_layout(
        output_width: f64,
        output_height: f64,
        tile_width: f64,
        tile_count: usize,
        card_count: usize,
        reference_count: usize,
        settings: SettingsPod,
    ) -> Geometry {
        tile_layout(
            output_width,
            output_height,
            tile_width,
            tile_count,
            card_count,
            reference_count,
            settings.into(),
        )
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_sidebar_area(
        base: Rect,
        band_width: f64,
        right: u8,
    ) -> Rect {
        sidebar_area(
            base,
            Geometry {
                band_width,
                ..Geometry::default()
            },
            right != 0,
        )
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_desktop_area(
        base: Rect,
        reservation: f64,
        desktop_width: f64,
        right: u8,
    ) -> Rect {
        desktop_area(
            base,
            Geometry {
                reservation,
                desktop_width,
                ..Geometry::default()
            },
            right != 0,
        )
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_native_tile_clip(tile: Rect, desktop: Rect) -> Rect {
        native_tile_clip(tile, desktop)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_overview_transition_progress(
        start: f64,
        current: f64,
        opening: u8,
    ) -> f64 {
        overview_transition_progress(start, current, opening != 0)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_transition_box(
        from: Rect,
        to: Rect,
        progress: f64,
    ) -> Rect {
        transition_box(from, to, progress)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_transition_box_within(
        from: Rect,
        to: Rect,
        progress: f64,
        bounds: Rect,
    ) -> Rect {
        transition_box_within(from, to, progress, bounds)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_edge_viewport(
        bounds: Rect,
        left: f64,
        right: f64,
        top: f64,
        bottom: f64,
    ) -> EdgeViewport {
        edge_viewport(bounds, left, right, top, bottom)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_scrolling_flight(
        from: Rect,
        to: Rect,
        a: EdgeViewport,
        b: EdgeViewport,
        progress: f64,
    ) -> ScrollingFlightFrame {
        scrolling_flight_frame(from, to, a, b, progress)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_stage_edge_transfer(
        from: Rect,
        to: Rect,
        a: EdgeViewport,
        b: EdgeViewport,
        progress: f64,
    ) -> ScrollingFlightFrame {
        edge_transfer_frame(from, to, a, b, progress)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    #[test] // ST-01: gesture progress follows a reversal and clamps at either end.
    fn reversible_visibility() {
        near(visibility_gesture_progress(0.4, 20.0, 100.0), 0.6);
        near(visibility_gesture_progress(0.4, -20.0, 100.0), 0.2);
        assert_eq!(visibility_gesture_progress(0.4, -200.0, 100.0), 0.0);
        assert_eq!(visibility_gesture_progress(0.4, 200.0, 100.0), 1.0);
    }

    #[test] // ST-02: fit uses reserved aspect; no cards or unusable output releases space.
    fn coupled_fit_and_overflow() {
        let s = Settings::default();
        let g = layout(1200.0, 600.0, 5, s, None, 0.0);
        near(g.card_height / g.card_width, 600.0 / g.desktop_width);
        near(g.card_top(4, 0.0) + g.card_height, 600.0 - g.padding_bottom);
        let overflow = layout(1200.0, 600.0, 30, s, None, 0.0);
        assert!(overflow.max_scroll > 0.0);
        near(overflow.reveal(29, 0.0), overflow.max_scroll);
        assert_eq!(
            overflow.hit(overflow.padding, 587.0, overflow.max_scroll),
            Some(29)
        );
        for (width, count) in [(1200.0, 0), (100.0, 2)] {
            let empty = layout(width, 600.0, count, s, None, 0.0);
            assert!(!empty.enabled());
            assert_eq!(empty.reservation, 0.0);
            assert_eq!(empty.desktop_width, width);
        }
    }

    #[test]
    fn frozen_width_even_spacing_does_not_create_scroll_range() {
        let settings = Settings {
            min_width: 40.0,
            even_spacing: true,
            ..Settings::default()
        };
        let g = layout(1200.0, 600.0, 4, settings, Some(40.0), 1200.0);
        assert_eq!(g.card_width, 40.0);
        assert!(g.card_gap > settings.card_gap);
        assert_eq!(g.max_scroll, 0.0);
        near(
            g.card_top(3, 0.0) + g.card_height,
            g.height - g.padding_bottom,
        );
    }

    #[test] // ST-02: uneven tiles share a preview scale and reference stack spacing.
    fn shared_tile_scale() {
        let s = Settings {
            even_spacing: true,
            ..Settings::default()
        };
        let a = tile_layout(1400.0, 800.0, 400.0, 2, 2, 4, s);
        let b = tile_layout(1400.0, 800.0, 1000.0, 2, 4, 4, s);
        near(a.card_width / 400.0, b.card_width / 1000.0);
        near(a.card_height, b.card_height);
        near(a.card_gap, b.card_gap);
        near(
            b.card_top(3, 0.0) + b.card_height,
            b.height - b.padding_bottom,
        );
        assert!(!tile_layout(1400.0, 800.0, 400.0, 2, 0, 4, s).enabled());
    }

    #[test] // ST-03/04: activation extends into padding, but strict hits do not.
    fn activation_gap_and_reverse_order_tie() {
        let clip = Rect::new(0.0, 0.0, 50.0, 100.0);
        let cards = [
            Rect::new(10.0, 10.0, 30.0, 30.0),
            Rect::new(10.0, 60.0, 30.0, 30.0),
            Rect::new(10.0, 110.0, 30.0, 30.0),
        ];
        assert_eq!(activation_card_at(&cards, clip, 5.0, 50.0), Some(1));
        assert_eq!(activation_card_at(&cards, clip, 5.0, 99.0), Some(1));
        assert_eq!(activation_card_at(&cards, clip, 50.0, 50.0), None);
        let g = layout(1200.0, 600.0, 2, Settings::default(), None, 0.0);
        assert_eq!(g.hit(g.padding, g.card_top(1, 0.0) - 1.0, 0.0), None);
    }

    #[test] // ST-06: scrolling retains pixel width and restores native maximize state.
    fn tape_width_and_foreign_round_trip() {
        assert!(push_scrolling_tape(true, true, 2, false));
        assert!(!push_scrolling_tape(true, true, 1, false));
        assert!(!push_scrolling_tape(true, false, 2, false));
        assert!(!push_scrolling_tape(true, true, 2, true));
        let scale = pushed_column_scale(1000.0, 200.0, 1.0);
        let written = pushed_column_fraction(0.5, scale);
        near(written * 800.0, 500.0);
        let state = ColumnFraction {
            native: 0.5,
            written,
            scale,
            fill: None,
        };
        assert_eq!(foreign_column_native(state, written), state);
        let filled = foreign_column_native(state, 1.0);
        assert_eq!(filled.native, 1.0);
        let restored = foreign_column_native(
            ColumnFraction {
                written: 1.0,
                scale: 0.6,
                ..filled
            },
            written,
        );
        assert_eq!(restored.native, 0.5);
        assert_eq!(restored.fill, None);
    }

    #[test] // ST-07/08: reservation includes desktop gap, restores size, and never scales y.
    fn desktop_reservation_and_input() {
        let base = Rect::new(-200.0, 30.0, 1000.0, 600.0);
        let g = layout(base.width, base.height, 3, Settings::default(), None, 0.0);
        let desktop = desktop_area(base, g, false);
        near(desktop.x - sidebar_area(base, g, false).right(), 12.0);
        assert_eq!(reserved_work_area(base, g.reservation, 1.0, false), desktop);
        assert_eq!(reserved_work_area(base, g.reservation, 0.0, false), base);
        assert_eq!(reserved_work_area(base, g.reservation, 1.0, true).x, base.x);
        assert_eq!(
            desktop_input_position(base, desktop, desktop.x, 120.0),
            (base.x, 120.0)
        );
    }

    #[test] // ST-07: owner follows lifecycle, not visual progress.
    fn overview_handoff_and_cover_policy() {
        use OverviewPhase::*;
        use OverviewRenderOwner::*;
        assert_eq!(overview_render_owner(Active, true), Overview);
        assert_eq!(overview_render_owner(Releasing, false), Overview);
        assert_eq!(overview_render_owner(Releasing, true), PreparedStage);
        assert_eq!(overview_render_owner(Inactive, true), Stage);
        assert!(!overview_sidebar_slides(true, Releasing));
        assert!(overview_sidebar_slides(true, Active));
        near(overview_transition_progress(0.4, 0.2, false), 0.5);
        assert!(covers_strip(CoverMode::Fullscreen, false));
        assert!(!covers_strip(CoverMode::Maximized, false));
        assert!(covers_strip(CoverMode::Maximized, true));
        assert!(!desktop_edge_applies(true, true, false, false, false));
        assert_eq!(transition_progress(0.0, 0.0), 1.0);
    }

    #[test]
    fn bounded_flight_fits_growing_endpoints_and_preserves_tile_height() {
        let bounds = Rect::new(-100.0, 20.0, 200.0, 100.0);
        let from = Rect::new(-140.0, 0.0, 50.0, 50.0);
        let to = Rect::new(0.0, 75.0, 300.0, 150.0);
        assert_eq!(
            transition_box_within(from, to, 0.0, bounds),
            Rect::new(-100.0, 20.0, 50.0, 50.0)
        );
        assert_eq!(transition_box_within(from, to, 1.0, bounds), bounds);
        let mid = transition_box_within(from, to, 0.5, bounds);
        assert_eq!(mid, Rect::new(-100.0, 20.0, 181.25, 93.75));
        assert_eq!(
            native_tile_clip(from, bounds),
            Rect::new(-100.0, 0.0, 10.0, 50.0)
        );
        assert_eq!(
            native_tile_clip(bounds, Rect::new(200.0, 0.0, 30.0, 20.0)),
            Rect::new(200.0, 20.0, 0.0, 100.0)
        );
    }

    #[test] // ST-06/07: native seams remain clipped even without effects; hidden columns stay hidden.
    fn clips_survive_scrolling_handoff() {
        let a = desktop_edge_viewport(Rect::new(0.0, 0.0, 100.0, 100.0), 0.0, false, true);
        let b = EdgeViewport {
            fixed_outer_x: 320.0,
            fixed_outer_edge: 2,
            reveal_decorations: 1,
            ..desktop_edge_viewport(Rect::new(120.0, 0.0, 200.0, 100.0), 12.0, false, true)
        };
        assert_eq!(edge_opacity(a, 100.0, 50.0), 0.0);
        assert_eq!(edge_opacity(a, 99.0, 50.0), 1.0);
        let hidden_a = Rect::new(110.0, 10.0, 20.0, 20.0);
        let hidden_b = Rect::new(340.0, 10.0, 40.0, 20.0);
        let mid = scrolling_flight_frame(hidden_a, hidden_b, a, b, 0.5);
        assert!(mid.window.x >= mid.viewport.bounds.right());
        assert!(mid.viewport.left > 0.0 && mid.viewport.right > 0.0);
        assert_eq!(mid.viewport.fixed_outer_edge, 0);
        assert_eq!(mid.viewport.reveal_decorations, 0);
        assert_eq!(
            edge_transfer_frame(hidden_a, hidden_b, a, b, 0.2).window,
            hidden_a
        );
        let from = Rect::new(20.0, 10.0, 20.0, 20.0);
        let to = Rect::new(150.0, 10.0, 40.0, 30.0);
        let midpoint = edge_transfer_frame(from, to, a, b, 0.5);
        assert_eq!(midpoint.viewport, b);
        near(midpoint.window.right(), b.bounds.x);
        assert_eq!(edge_transfer_frame(from, to, a, b, 0.0).window, from);
        assert_eq!(edge_transfer_frame(from, to, a, b, 1.0).window, to);
    }
}
