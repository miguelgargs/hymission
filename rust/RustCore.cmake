# Build the host Rust static library only when the experimental adapter is enabled.
if(CMAKE_CROSSCOMPILING)
  message(FATAL_ERROR "HYMISSION_USE_RUST_CORE currently supports native Linux builds only")
endif()
find_program(HYMISSION_CARGO cargo REQUIRED)
find_program(HYMISSION_RUSTC rustc REQUIRED)
find_package(Threads REQUIRED)
execute_process(COMMAND "${HYMISSION_RUSTC}" --version --verbose
  OUTPUT_VARIABLE hymission_rust_version COMMAND_ERROR_IS_FATAL ANY)
string(REGEX MATCH "host: ([^\r\n]+)" hymission_rust_host_line "${hymission_rust_version}")
if(NOT hymission_rust_host_line)
  message(FATAL_ERROR "Cannot determine the native rustc target")
endif()
set(hymission_rust_triple "${CMAKE_MATCH_1}")
set(hymission_rust_dir "${CMAKE_CURRENT_LIST_DIR}")
set(hymission_rust_target "${CMAKE_CURRENT_BINARY_DIR}/hymission-rust-target")
set(hymission_rust_archive "${hymission_rust_target}/${hymission_rust_triple}/release/libhymission_core.a")

add_custom_command(
  OUTPUT "${hymission_rust_archive}"
  COMMAND "${CMAKE_COMMAND}" -E env "RUSTC=${HYMISSION_RUSTC}"
    "${HYMISSION_CARGO}" build --release --locked --offline --target "${hymission_rust_triple}"
    --manifest-path "${hymission_rust_dir}/Cargo.toml" --target-dir "${hymission_rust_target}"
  DEPENDS
    "${hymission_rust_dir}/Cargo.toml"
    "${hymission_rust_dir}/Cargo.lock"
    "${hymission_rust_dir}/src/lib.rs"
    "${hymission_rust_dir}/src/ffi.rs"
    "${hymission_rust_dir}/src/overview.rs"
    "${hymission_rust_dir}/src/stage.rs"
    "${hymission_rust_dir}/src/tiles.rs"
  VERBATIM
)
add_custom_target(hymission-rust-archive DEPENDS "${hymission_rust_archive}")
add_library(hymission-rust-core STATIC IMPORTED)
set_target_properties(hymission-rust-core PROPERTIES IMPORTED_LOCATION "${hymission_rust_archive}")
add_dependencies(hymission-rust-core hymission-rust-archive)

function(hymission_enable_rust_core target)
  target_compile_definitions(${target} PRIVATE HYMISSION_RUST_CORE=1)
  target_link_libraries(${target} PRIVATE hymission-rust-core Threads::Threads ${CMAKE_DL_LIBS} m rt util)
  # The C ABI is internal to this executable or plugin, not exported to Hyprland.
  target_link_options(${target} PRIVATE "LINKER:--exclude-libs,libhymission_core.a")
endfunction()
