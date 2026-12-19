#pragma once

// Private, fixed-size Stage ABI. No compositor objects or owned buffers cross it.
#include "stage_logic.hpp"

namespace hymission::stage::rust_policy {
struct RectPod { double x, y, width, height; };
struct SettingsPod {
    double minWidth, maxWidth, padding, cardGap, desktopGap, paddingTop, paddingRight, paddingBottom;
    std::uint8_t evenSpacing;
};
struct GeometryPod {
    double cardWidth, cardHeight, bandWidth, reservation, desktopWidth, height;
    double padding, paddingTop, paddingBottom, cardGap, maxScroll;
    std::size_t count;
};
struct ViewportPod {
    RectPod box;
    double left, right, top, bottom, fixedOuterX;
    std::uint8_t fixedOuterEdge, revealDecorations;
};
struct FlightPod { RectPod window; ViewportPod viewport; };
struct ColumnFractionPod {
    double native, written, scale, writtenBeforeFill, nativeBeforeFill;
    std::uint8_t hasFill;
};

extern "C" {
double hymission_rust_stage_visibility_gesture_progress(double start, double displacement, double distance);
// Phase: inactive/active/releasing = 0/1/2. Owner: Stage/Overview/prepared Stage = 0/1/2.
std::uint8_t hymission_rust_stage_overview_render_owner(std::uint8_t phase, std::uint8_t prepared);
RectPod hymission_rust_stage_reserved_work_area(RectPod area, double reservation, double progress, std::uint8_t right);
double hymission_rust_stage_pushed_column_scale(double width, double reservation, double progress);
double hymission_rust_stage_pushed_column_fraction(double native, double scale);
double hymission_rust_stage_native_column_fraction(double written, double scale);
ColumnFractionPod hymission_rust_stage_foreign_column_native(ColumnFractionPod state, double current);
GeometryPod hymission_rust_stage_layout(double width, double height, std::size_t count, SettingsPod settings,
                                       std::uint8_t frozen, double frozenWidth, double outputWidth);
GeometryPod hymission_rust_stage_tile_layout(double outputWidth, double outputHeight, double tileWidth,
    std::size_t tileCount, std::size_t cardCount, std::size_t referenceCount, SettingsPod settings);
RectPod hymission_rust_stage_sidebar_area(RectPod base, double bandWidth, std::uint8_t right);
RectPod hymission_rust_stage_desktop_area(RectPod base, double reservation, double desktopWidth, std::uint8_t right);
RectPod hymission_rust_stage_native_tile_clip(RectPod tile, RectPod desktop);
double hymission_rust_stage_overview_transition_progress(double start, double current, std::uint8_t opening);
RectPod hymission_rust_stage_transition_box(RectPod from, RectPod to, double progress);
RectPod hymission_rust_stage_transition_box_within(RectPod from, RectPod to, double progress, RectPod bounds);
ViewportPod hymission_rust_stage_edge_viewport(RectPod box, double left, double right, double top, double bottom);
FlightPod hymission_rust_stage_scrolling_flight(RectPod from, RectPod to, ViewportPod a, ViewportPod b, double progress);
FlightPod hymission_rust_stage_edge_transfer(RectPod from, RectPod to, ViewportPod a, ViewportPod b, double progress);
}

inline SettingsPod pack(Settings s) {
    return {s.minWidth, s.maxWidth, s.padding, s.cardGap, s.desktopGap, s.paddingTop, s.paddingRight, s.paddingBottom, s.evenSpacing};
}
inline Geometry unpack(GeometryPod g) {
    return {g.cardWidth, g.cardHeight, g.bandWidth, g.reservation, g.desktopWidth, g.height,
            g.padding, g.paddingTop, g.paddingBottom, g.cardGap, g.maxScroll, g.count};
}
inline RectPod pack(Rect r) { return {r.x, r.y, r.width, r.height}; }
inline Rect unpack(RectPod r) { return {r.x, r.y, r.width, r.height}; }
inline ViewportPod pack(const EdgeViewport& v) {
    const std::uint8_t edge = v.fixedOuterEdge == FixedOuterEdge::Left ? 1 : v.fixedOuterEdge == FixedOuterEdge::Right ? 2 : 0;
    return {pack(v.box), v.left, v.right, v.top, v.bottom, v.fixedOuterX, edge, v.revealDecorations};
}
inline EdgeViewport unpack(ViewportPod v) {
    const auto edge = v.fixedOuterEdge == 1 ? FixedOuterEdge::Left : v.fixedOuterEdge == 2 ? FixedOuterEdge::Right : FixedOuterEdge::None;
    return {unpack(v.box), v.left, v.right, v.top, v.bottom, edge, v.fixedOuterX, v.revealDecorations != 0};
}
inline ScrollingFlightFrame unpack(FlightPod f) { return {unpack(f.window), unpack(f.viewport)}; }
inline ColumnFractionPod pack(const ColumnFraction& state) {
    const auto fill = state.fill.value_or(ColumnFraction::Fill{0, 0});
    return {state.native, state.written, state.scale, fill.writtenBeforeFill, fill.nativeBeforeFill, state.fill.has_value()};
}
inline ColumnFraction unpack(ColumnFractionPod state) {
    ColumnFraction result{state.native, state.written, state.scale, std::nullopt};
    if (state.hasFill)
        result.fill = ColumnFraction::Fill{state.writtenBeforeFill, state.nativeBeforeFill};
    return result;
}
}
