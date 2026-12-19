{ pkgs, hyprland, plugin, variant, preflightOnly ? false, behavior ? false, checkShutdown ? false }:
assert !(preflightOnly && behavior);
let
  artifactDir = "/var/tmp/hymission-smoke";
  modeArg = if preflightOnly then " --preflight" else if behavior then " --behavior" else "";
  runTimeout = if behavior then 240 else 180;
  pluginSo = if preflightOnly then "/unused/libhymission.so" else "${plugin}/lib/libhymission.so";
  luaConfig = pkgs.writeText "hymission-vm-smoke.lua" ''
    hl.monitor({ output = "", mode = "preferred", position = "auto-right", scale = "1" })
    hl.config({
        animations = { enabled = false },
        debug = { disable_logs = false },
        ecosystem = { enforce_permissions = true },
        misc = { disable_hyprland_logo = true, disable_splash_rendering = true },
        xwayland = { enabled = false },
    })
    hl.permission({ binary = [[\Q${pkgs.grim}/bin/\E(grim|[.]grim-wrapped)]], type = "screencopy", mode = "allow" })
    ${pkgs.lib.optionalString (!preflightOnly) ''
      hl.permission({ binary = [[\Q${pluginSo}\E]], type = "plugin", mode = "allow" })
    ''}
  '';

  guest = pkgs.writeShellApplication {
    name = "hymission-vm-smoke-guest";
    runtimeInputs = with pkgs; [
      coreutils jq procps util-linux grim foot dbus findutils gnugrep gawk
      diffutils gnused which hyprland
    ];
    text = (builtins.readFile ./vm-smoke-guest.sh)
      + pkgs.lib.optionalString behavior ("\n" + builtins.readFile ./vm-behavior-lifecycle.sh);
  };

  runner = pkgs.writeShellApplication {
    name = "hymission-vm-smoke";
    runtimeInputs = with pkgs; [ coreutils dbus ];
    text = ''
      if [ "$#" -ne 0 ] || [ "$(id -un)" != hymission ]; then
        echo 'Usage: runuser -u hymission -- /run/current-system/sw/bin/hymission-vm-smoke' >&2
        exit 2
      fi

      # Do not reuse the caller's display, compositor, or session bus sockets.
      unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET HYPRLAND_INSTANCE_SIGNATURE
      unset DBUS_SESSION_BUS_ADDRESS DBUS_SESSION_BUS_PID DBUS_SESSION_BUS_WINDOWID
      unset XCURSOR_PATH
      XDG_RUNTIME_DIR=$(mktemp -d /tmp/hymission-runtime.XXXXXXXX)
      export XDG_RUNTIME_DIR LIBSEAT_BACKEND=seatd XDG_DATA_DIRS=/run/current-system/sw/share
      export HYMISSION_VM_CHECK_SHUTDOWN=${if checkShutdown then "1" else "0"}
      trap 'rm -rf -- "$XDG_RUNTIME_DIR"' EXIT

      printf 'variant=%s\nhyprland=%s\nplugin=%s\n' ${pkgs.lib.escapeShellArg (if preflightOnly then "none" else variant)} ${hyprland} ${pluginSo} >${artifactDir}/build-variant.txt
      cd "$HOME"
      timeout --kill-after=10s ${toString runTimeout}s dbus-run-session -- \
        ${guest}/bin/hymission-vm-smoke-guest \
        ${hyprland} ${pluginSo} ${luaConfig} ${artifactDir}${modeArg}
    '';
  };
in
pkgs.testers.runNixOSTest {
  name = if checkShutdown then "hymission-vm-shutdown-probe" else if preflightOnly then "hymission-vm-preflight" else if behavior then "hymission-vm-behavior-${variant}" else "hymission-vm-smoke";

  nodes.machine = {
    system.stateVersion = "24.11";
    environment.systemPackages = [ runner pkgs.util-linux ];
    users.users.hymission = {
      isNormalUser = true;
      extraGroups = [ "video" "render" ];
    };
    systemd.tmpfiles.rules = [ "d ${artifactDir} 0750 hymission users -" ];
    # The driver launches a guest user process without an interactive tty login.
    services.seatd = { enable = true; group = "video"; };
    systemd.services.seatd.environment.SEATD_VTBOUND = "0";
    fonts.fontconfig.enable = true;
    fonts.packages = [ pkgs.dejavu_fonts ];

    hardware.graphics = {
      enable = true;
      package = pkgs.mesa;
    };
    boot.kernelModules = [ "virtio_gpu" ];
    virtualisation = {
      cores = 4;
      memorySize = 8192;
      resolution = { x = 1920; y = 1080; };
      qemu.options = [ "-vga none -device virtio-gpu-pci" ];
    };
  };

  testScript = ''
    machine.start()
    machine.wait_for_unit("multi-user.target")
    machine.wait_for_unit("systemd-tmpfiles-setup.service")
    machine.wait_for_unit("seatd.service")

    artifacts = "${artifactDir}"
    status = None
    try:
        status, _ = machine.execute(
            f"runuser -u hymission -- /run/current-system/sw/bin/hymission-vm-smoke "
            f"> {artifacts}/runner.log 2>&1",
            timeout=${toString (runTimeout + 30)},
        )
    finally:
        try:
            _, logs = machine.execute(
                f"find {artifacts} -type f -name '*.log' -print "
                f"-exec tail -n 200 {{}} \\;",
                timeout=30,
            )
            print(f"Hymission logs (last 200 lines per file):\n{logs}")
        finally:
            machine.copy_from_machine(artifacts)

    assert status == 0, f"Hymission VM runner exited with status {status}"
  '';
}
