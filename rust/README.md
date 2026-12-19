# Rust migration status

This worktree uses [SPECS.md](../SPECS.md) as the behavior contract. The first migration slice is a dependency-free Rust policy library, not a second plugin or a replacement for the existing C++ controllers.

| Spec area | Rust implementation | Runtime integration with `HYMISSION_USE_RUST_CORE=ON` |
| --- | --- | --- |
| OV / WS | Scope/argument policy, selection and exit focus, preview hit testing and navigation, workspace routing, strip gaps, and gesture decisions | Cyclic preview selection delegates to Rust; the rest is tested independently. |
| ST | Sidebar fit, reservation and hit geometry, scrolling column fractions, visibility/cover decisions, Overview ownership, and flight/clipping geometry | Transition easing delegates to Rust; the rest is tested independently. |
| TL | Tile model, validated transactions, ownership/history, relative selectors, divider snapshots, and drop geometry | Tile-relative workspace resolution delegates to Rust; the model and other decisions are not yet authoritative in the plugin. |

## Build the Rust-backed plugin

```sh
nix run .#build-rust-plugin
```

This builds the hybrid package against the locked Hyprland and prints the absolute Nix store path to `libhymission.so` on stdout. It does not load the plugin or run `hyprpm`. To keep a GC-rooted link to the package and its runtime closure, use `nix build .#hymission-rust --out-link result-rust`; the library is then `result-rust/lib/libhymission.so`. For a NixOS test VM, include the package in the guest closure rather than copying the library alone.

## Develop and verify

```sh
nix develop
cargo test --manifest-path rust/Cargo.toml --locked --offline
cargo fmt --manifest-path rust/Cargo.toml --all -- --check
cmake -S . -B build-rust -DHYMISSION_USE_RUST_CORE=ON
cmake --build build-rust
ctest --test-dir build-rust --output-on-failure
```

The flake exposes `.#hymission-rust` (hybrid plugin) and `.#checks.<system>.rust-core` (pure Rust tests). The original `.#hymission` and Meson build remain C++. Before the new files are tracked, use `path:$PWD` instead of `.` for Nix commands that need to see the new sources. The Rust crate has no dependency on Hyprland and needs no running compositor. The hybrid build still needs the matching Hyprland and search-helper dependencies. `cargo test` does not test native hook installation.

## Clean NixOS VM smoke tests (x86-64 Linux)

```sh
nix run -L .#hymission-preflight-vm # fresh VM, Hyprland only
nix run -L .#hymission-smoke-vm     # fresh VM, load the Rust-backed plugin
nix build -L .#checks.x86_64-linux.hymission-smoke # cacheable CI check
```

The `nix run` commands cache the software closure, not the test result: each invocation starts a disposable QEMU guest and prints a host artifact directory. Use `-- -o "$PWD/artifacts"` to select an existing writable directory. Use `-- --interactive` for a test-driver Python prompt, then call `machine.start()`, `machine.wait_for_unit("multi-user.target")`, and `machine.succeed("runuser -u hymission -- /run/current-system/sw/bin/hymission-vm-smoke")` to run the guest case manually. The preflight VM exposes the same guest command but has no Hymission plugin in its closure. If the `nix/` sources are still untracked, use `path:$PWD` instead of `.` so Git-flake filtering does not omit them.

The guest uses the locked Hyprland package and its `hyprctl`, a private session, and guest virtio-gpu/Mesa. The runner first maps a Foot client and captures a frame with no plugin. The smoke case then loads the store `.so` by absolute path, checks that Overview initialized, and requires the same compositor process to map a second client and produce a changed frame. It saves logs, JSON and PNGs. No host compositor socket, host GPU passthrough, SSH daemon, runtime downloads, or `hyprpm` is used. Use a runner with `/dev/kvm` access. This gate covers loading and basic compositor survival, not Overview interactions or hardware rendering.

## Boundary and next steps

- Keep native C++ API calls, hooks, render passes, window/workspace handles, and event-loop lifetimes in the existing adapter. The internal C ABI borrows primitive values or read-only buffers for the duration of a call; it does not share C++ objects or Rust allocations across the boundary.
- Move authoritative state one controller at a time. First publish the Rust tile transaction result through the existing native placement/rollback path. Then move Overview and Stage controller decisions with replay tests for interrupted gestures, lock, hotplug, render ownership, and delayed commits. The layout engines, preview composition, search helper, Lua and IPC interfaces, and remaining C++ policies are not ported by this slice.
- Prefer the existing Rust `hyprland` crate for future **out-of-process** IPC consumers rather than implementing socket transport again. No IPC dependency is necessary for the in-process policy library; an IPC client does not provide renderer hooks or compositor-private state.
- Run the exact-binary hook audit and private nested smoke before claiming compatibility. Follow [AGENTS.md](../AGENTS.md) for any live reload.
