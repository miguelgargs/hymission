{
  description = "Hymission compatibility with Hyprland development HEAD";
  inputs.hyprland.url = "github:hyprwm/Hyprland/main";
  inputs.nixpkgs.follows = "hyprland/nixpkgs";
  outputs = { self, hyprland, nixpkgs, ... }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      eachSystem = nixpkgs.lib.genAttrs systems;
      pkgsFor = system: import nixpkgs {
        inherit system;
        overlays = [ hyprland.overlays.hyprland-packages ];
      };
      # Do not rebuild the plugin just because a VM assertion or docs change.
      pluginSrc = nixpkgs.lib.fileset.toSource {
        root = ./.;
        fileset = nixpkgs.lib.fileset.unions [
          ./CMakeLists.txt ./LICENSE ./src ./tools
          ./rust/Cargo.toml ./rust/Cargo.lock ./rust/RustCore.cmake ./rust/src
        ];
      };
      # Both guests use the very same Hyprland package as the plugin build.
      vmPkgs = pkgsFor "x86_64-linux";
      mkVmTest = options: import ./nix/vm-smoke.nix ({
        pkgs = vmPkgs;
        inherit (vmPkgs) hyprland;
        plugin = self.packages.x86_64-linux.hymission-rust;
        variant = "rust";
      } // options);
      vmPreflight = mkVmTest { preflightOnly = true; };
      vmShutdownProbe = mkVmTest { preflightOnly = true; checkShutdown = true; };
      vmSmoke = mkVmTest {};
      vmBehavior = mkVmTest { behavior = true; };
      vmBehaviorCpp = mkVmTest {
        behavior = true;
        variant = "cpp";
        plugin = self.packages.x86_64-linux.hymission;
      };
      vmApp = pkgs: name: test: description: {
        type = "app";
        meta.description = description;
        program = "${pkgs.writeShellScript name ''
          set -eu
          artifacts="$(${pkgs.coreutils}/bin/mktemp -d "''${TMPDIR:-/tmp}/${name}.XXXXXXXX")"
          printf 'Guest logs and frames: %s\n' "$artifacts" >&2
          # Give every invocation its own VM disks, sockets, and artifact exchange.
          TMPDIR="$(${pkgs.coreutils}/bin/mktemp -d /tmp/hyvm.XXXXXXXX)"
          export TMPDIR XDG_RUNTIME_DIR="$TMPDIR"
          trap '${pkgs.coreutils}/bin/rm -rf -- "$TMPDIR"' EXIT
          ${test.driver}/bin/nixos-test-driver -o "$artifacts" "$@"
        ''}";
      };
    in {
      packages = eachSystem (system:
        let
          pkgs = pkgsFor system;
          hymission = pkgs.hyprlandPlugins.mkHyprlandPlugin {
            pluginName = "hymission";
            version = "0.13.0";
            src = pluginSrc;
            # python3 registers the hook ABI type check (tools/verify_dev_hooks.py --types-only).
            nativeBuildInputs = with pkgs; [ cmake pkg-config python3 ];
            buildInputs = with pkgs; [ lua glib gtk4 libadwaita gtk4-layer-shell wayland ];
            # LD_PRELOAD probes need compositor symbols, absent in Nix's ELF wrapper.
            cmakeFlags = [
              "-DBUILD_TESTING=ON"
              "-DHYPRLAND_TEST_EXECUTABLE=${pkgs.hyprland}/bin/.Hyprland-wrapped"
            ];
            meta = { description = "Mission Control overview for Hyprland development HEAD"; license = pkgs.lib.licenses.gpl3Only; };
            doCheck = true;
            checkPhase = ''
              runHook preCheck
              ctest --output-on-failure
              runHook postCheck
            '';
          };
          hymission-rust = hymission.overrideAttrs (old: {
            pname = "hymission-rust";
            nativeBuildInputs = old.nativeBuildInputs ++ (with pkgs; [ cargo rustc ]);
            cmakeFlags = old.cmakeFlags ++ [ "-DHYMISSION_USE_RUST_CORE=ON" ];
            preConfigure = (old.preConfigure or "") + ''
              export CARGO_HOME="$TMPDIR/hymission-cargo-home"
            '';
          });
        in { inherit hymission hymission-rust; default = hymission; });
      apps = eachSystem (system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          plugin = self.packages.${system}.hymission-rust;
        in {
          build-rust-plugin = {
            type = "app";
            meta.description = "Build Hymission with the Rust core and print the shared library path";
            program = "${pkgs.writeShellScript "build-rust-plugin" ''
              so="${plugin}/lib/libhymission.so"
              if [[ ! -s "$so" ]]; then
                printf 'Hymission shared library not found: %s\n' "$so" >&2
                exit 1
              fi
              printf '%s\n' "$so"
            ''}";
          };
        } // nixpkgs.lib.optionalAttrs (system == "x86_64-linux") {
          hymission-preflight-vm = vmApp pkgs "hymission-preflight-vm" vmPreflight
            "Boot a fresh VM and check that unmodified Hyprland can render";
          hymission-shutdown-probe-vm = vmApp pkgs "hymission-shutdown-probe-vm" vmShutdownProbe
            "Probe graceful shutdown of the pinned Hyprland without Hymission";
          hymission-smoke-vm = vmApp pkgs "hymission-smoke-vm" vmSmoke
            "Boot a fresh VM and run the Rust-backed Hymission smoke test";
          hymission-behavior-vm = vmApp pkgs "hymission-behavior-vm" vmBehavior
            "Boot a fresh VM and check Overview, Stage, and Tiles with the Rust adapter";
          hymission-behavior-cpp-vm = vmApp pkgs "hymission-behavior-cpp-vm" vmBehaviorCpp
            "Run the same behavioral checks in a fresh VM with the C++ reference";
        });
      devShells = eachSystem (system:
        let pkgs = import nixpkgs { inherit system; };
        in {
          default = pkgs.mkShell {
            inputsFrom = [ self.packages.${system}.hymission ];
            packages = with pkgs; [ cargo rustc rustfmt clippy ];
          };
        });
      checks = eachSystem (system:
        let pkgs = import nixpkgs { inherit system; };
        in {
          inherit (self.packages.${system}) hymission;
          rust-core = pkgs.runCommand "hymission-rust-core-test" {
            nativeBuildInputs = with pkgs; [ cargo rustc ];
          } ''
            export CARGO_HOME="$TMPDIR/hymission-cargo-home"
            cargo test --manifest-path ${self}/rust/Cargo.toml --target-dir "$TMPDIR/target" --locked --offline
            touch "$out"
          '';
        } // nixpkgs.lib.optionalAttrs (system == "x86_64-linux") {
          hymission-preflight = vmPreflight;
          hymission-smoke = vmSmoke;
          hymission-behavior = vmBehavior;
          hymission-behavior-cpp = vmBehaviorCpp;
        });
    };
}
