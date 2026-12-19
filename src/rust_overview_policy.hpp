#pragma once

#include <cstddef>
#include <cstdint>

// Internal ABI paired with overview.rs::bridge. Nonempty ranges are borrowed
// for the call only; empty ranges may be null. No native objects cross here.
namespace hymission::rust_overview_policy {

struct PreviewRect {
    double x;
    double y;
    double width;
    double height;
};

extern "C" {
// Toggle codes: 0/1/2 = default/compact/broad, bit 2 = reverse, -1 = invalid.
std::int32_t hymission_rust_overview_parse_toggle(const char* data, std::size_t len);

// Index results use SIZE_MAX for no match; direction is left/right/up/down = 0/1/2/3.
std::size_t hymission_rust_overview_hit_test(const PreviewRect* rects, std::size_t len, double x, double y);
std::size_t hymission_rust_overview_directional_neighbor(const PreviewRect* rects, std::size_t len, std::size_t current, std::int32_t direction);

bool hymission_rust_overview_gesture_commits(bool opening, double openness, double speed, double threshold, bool cancelled);
bool hymission_rust_overview_recommand_can_transfer(std::int32_t current, std::int32_t gesture);
std::int32_t hymission_rust_overview_recommand_commit_side(double progress, bool opening, double speed, double threshold, bool cancelled);

// Gesture distance is positive; average visual speed is in transition units.
bool hymission_rust_overview_workspace_swipe_commits(double gesture_delta, double gesture_distance, double cancel_ratio, double force_speed,
                                                   double transition_distance, double average_visual_speed, bool cancelled);

// Exit choices: 0 = none, 1 = selected, 2 = preferred, 3 = original.
std::uint8_t hymission_rust_overview_confirmed_exit(bool selected, bool preferred, bool original, bool activate_selection);
std::uint8_t hymission_rust_overview_gesture_exit(bool original, bool preferred, bool restores_focus, bool original_mapped);

// Returns 0/1/2 for ignore/rebuild/abort.
std::int32_t hymission_rust_overview_workspace_change(bool visible, bool applying_commit, bool transition_active, bool closing, bool internal_change, bool allows_switch);
}

} // namespace hymission::rust_overview_policy
