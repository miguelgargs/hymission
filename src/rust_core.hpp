#pragma once

#include <cstddef>
#include <cstdint>

// Private C ABI. The Rust static library borrows input buffers only for the call.
struct HymissionRustWorkspaceResult {
    std::int64_t value;
    bool found;
};

extern "C" {
std::size_t hymission_rust_cyclic_index(std::size_t count, std::size_t current, std::int32_t step);
double hymission_rust_stage_transition_progress(double elapsed, double duration);
HymissionRustWorkspaceResult hymission_rust_relative_target(
    const std::uint8_t* selector, std::size_t selectorLen, std::int64_t current,
    const std::int64_t* ordered, std::size_t orderedLen,
    const std::int64_t* unavailable, std::size_t unavailableLen);
}
