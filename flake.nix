{
  description = "Hymission compatibility with Hyprland development HEAD";
  inputs.hyprland.url = "github:hyprwm/Hyprland/main";
  inputs.nixpkgs.follows = "hyprland/nixpkgs";
  outputs = { self, hyprland, nixpkgs, ... }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      eachSystem = nixpkgs.lib.genAttrs systems;
    in {
      packages = eachSystem (system:
        let
          pkgs = import nixpkgs {
            inherit system;
            overlays = [ hyprland.overlays.hyprland-packages ];
          };
          hymission = pkgs.hyprlandPlugins.mkHyprlandPlugin {
            pluginName = "hymission";
            version = "0.13.0";
            src = self;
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
        });
    };
}
