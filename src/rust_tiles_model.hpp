#pragma once

#include <cstddef>
#include <cstdint>

namespace hymission::tiles::rust_model {
// Internal wire format; mirror tiles.rs::bridge. No C++ model objects cross it.
inline constexpr std::size_t tileCapacity = 3, historyCapacity = 64, errorCapacity = 96;
struct Geometry { double x, y, width, height; };
struct TileSnapshot {
    std::uint64_t id;
    std::int64_t workspace;
    double width;
    std::uint32_t historyCount;
    std::int64_t history[historyCapacity];
};
struct Snapshot {
    Geometry output;
    double minimum;
    std::uint64_t focused, nextId, generation;
    std::uint32_t tileCount;
    TileSnapshot tiles[tileCapacity];
};

enum Operation : std::uint32_t {
    Init = 0, Add = 1, Resize = 2, ResizePair = 3, Remove = 4, Focus = 5,
    Activate = 6, SetGeometry = 7, Restore = 8,
};
struct Request {
    std::uint32_t operation = Init;
    // Add: bit 0 = explicit width, bit 1 = insert before. Activate: 0 = focus, 1 = swap.
    std::uint32_t flags = 0;
    std::int32_t direction = 0;
    std::int64_t workspace = 0;
    std::uint64_t indexOrGeneration = 0;
    double widthOrMinimum = 0;
    Geometry output{};
};
struct Error { char bytes[errorCapacity]; };

// Returns zero on success, otherwise the number of error bytes written. Snapshot
// is replaced only on success. All pointers are borrowed for this call only.
extern "C" std::uint32_t hymission_rust_tiles_mutate(Snapshot*, const Request*, const Snapshot* restore, Error*);
} // namespace hymission::tiles::rust_model
