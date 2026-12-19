# shellcheck shell=bash
# Body for pkgs.writeShellApplication; also runnable with bash.
set -euo pipefail
set +m
umask 077

if (( $# < 4 || $# > 5 )) || { (( $# == 5 )) && [[ $5 != --preflight ]]; }; then
    printf 'Usage: %s HYPRLAND_PACKAGE PLUGIN_SO LUA_CONFIG ARTIFACT_DIR [--preflight]\n' "$0" >&2
    exit 2
fi
preflight=${5-}
mkdir -p -- "$4"
artifacts=$(mktemp -d -- "$(realpath -e -- "$4")/hymission-smoke.XXXXXXXX")
printf 'Smoke artifacts: %s\n' "$artifacts"
exec 3>&2
exec >"$artifacts/smoke.log" 2>&1

sandbox=
pids=()
phase=setup
cleanup() {
    local rc=$? pid instance log
    trap - EXIT
    trap '' INT TERM HUP
    set +e
    # Each long-lived child was started in its own session/process group.
    for pid in "${pids[@]}"; do kill -TERM -- "-$pid" 2>/dev/null || kill -TERM "$pid" 2>/dev/null; done
    if (( ${#pids[@]} )); then sleep 1; fi
    for pid in "${pids[@]}"; do
        kill -KILL -- "-$pid" 2>/dev/null || kill -KILL "$pid" 2>/dev/null
        wait "$pid" 2>/dev/null
    done
    if [[ -n $sandbox ]]; then
        for instance in "$sandbox/run/hypr/"*; do
            [[ -d $instance ]] || continue
            for log in "$instance/"*.log; do
                [[ -f $log ]] && cp -- "$log" "$artifacts/${instance##*/}-${log##*/}"
            done
        done
        rm -rf -- "$sandbox"
    fi
    printf 'exit=%s\nphase=%s\n' "$rc" "$phase" >"$artifacts/result.txt"
    printf 'Smoke exit=%s phase=%s; artifacts: %s\n' "$rc" "$phase" "$artifacts" >&3
    exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

die() { printf 'ERROR (%s): %s\n' "$phase" "$*" >&2; exit 1; }
(( EUID != 0 )) || die 'Run as a nonroot guest user.'
[[ -n ${DBUS_SESSION_BUS_ADDRESS:-} ]] || die 'Run under a private dbus-run-session.'
package=$(realpath -e -- "$1")
plugin=$2
config=$(realpath -e -- "$3")
hyprland=$package/bin/Hyprland
hyprctl=$package/bin/hyprctl
[[ -x $hyprland && -x $hyprctl ]] || die 'Package must contain bin/Hyprland and bin/hyprctl.'
if [[ $preflight != --preflight ]]; then
    plugin=$(realpath -e -- "$plugin") || die 'Plugin does not exist.'
    [[ -f $plugin && -r $plugin && $plugin != *[[:space:]]* ]] || die 'Plugin must be readable and its absolute path whitespace-free (IPC tokenization).'
fi
[[ -f $config && -r $config && $config == *.lua ]] || die 'Expected a readable Lua config.'

# The Hyprland signature alone uses more than 60 bytes of sockaddr_un.
sandbox=$(mktemp -d /tmp/hys.XXXXXX)
export HOME=$sandbox/home XDG_RUNTIME_DIR=$sandbox/run
export XDG_CONFIG_HOME=$sandbox/config XDG_CACHE_HOME=$sandbox/cache
export XDG_DATA_HOME=$sandbox/data XDG_STATE_HOME=$sandbox/state
export XDG_CONFIG_DIRS=$sandbox/config-dirs XDG_DATA_DIRS=$sandbox/data-dirs
mkdir -p -- "$HOME" "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" \
    "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CONFIG_DIRS" "$XDG_DATA_DIRS"
unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK I3SOCK XAUTHORITY XCURSOR_PATH
export XDG_SESSION_TYPE=wayland
export HYPRLAND_NO_SD_VARS=1 HYPRLAND_NO_SD_TARGET=1 HYPRLAND_NO_SD_NOTIFY=1

phase=boot
setsid "$hyprland" --config "$config" >"$artifacts/hyprland.stdout.log" 2>&1 &
compositor=$!
pids+=("$compositor")
printf 'pid=%s\npackage=%s\nconfig=%s\nplugin=%s\n' "$compositor" "$package" "$config" "$plugin" >"$artifacts/inputs.txt"

ctl() { timeout --kill-after=1s 5s "$hyprctl" -i "$signature" "$@"; }
# The pinned compositor writes the serving PID and Wayland socket in this order.
find_instance() {
    local lock pid socket
    for lock in "$XDG_RUNTIME_DIR/hypr/"*/hyprland.lock; do
        [[ -f $lock ]] || continue
        { IFS= read -r pid && IFS= read -r socket; } <"$lock" || continue
        [[ $pid == "$compositor" && $socket =~ ^wayland-[0-9]+$ ]] || continue
        instance=${lock%/hyprland.lock}
        signature=${instance##*/}
        ipc=$instance/.socket.sock
        wayland=$XDG_RUNTIME_DIR/$socket
        [[ -S $ipc && -S $wayland ]] || continue
        export WAYLAND_DISPLAY=$socket HYPRLAND_INSTANCE_SIGNATURE=$signature
        return 0
    done
    return 1
}
poll() {
    local budget=$1 deadline
    shift
    deadline=$((SECONDS + budget))
    while (( SECONDS < deadline )); do
        kill -0 "$compositor" 2>/dev/null || die 'Hyprland exited; see compositor log.'
        if "$@"; then return 0; fi
        sleep 0.25
    done
    die "Timed out waiting for $*"
}
poll 25 find_instance
socket_ids() { stat -c '%d:%i' -- "$ipc" "$wayland"; }
original_sockets=$(socket_ids)
cp -- "$instance/hyprland.lock" "$artifacts/hyprland.lock"
printf 'signature=%s\nipc=%s\nwayland=%s\n%s\n' "$signature" "$ipc" "$wayland" "$original_sockets" >"$artifacts/sockets.txt"
same_instance() {
    kill -0 "$compositor" 2>/dev/null && [[ -S $ipc && -S $wayland ]] &&
        cmp -s -- "$instance/hyprland.lock" "$artifacts/hyprland.lock" &&
        [[ $(socket_ids) == "$original_sockets" ]]
}

phase=baseline-output
# Use the guest's virtual connector when available. FALLBACK is not a test output.
output=
find_output() {
    ctl -j monitors >"$artifacts/monitors.json" &&
        output=$(jq -er '[.[] | select(.name != "FALLBACK" and .width > 0 and .height > 0)] | first | .name // empty' \
            "$artifacts/monitors.json")
}
ctl -j version >"$artifacts/version.json"
ctl systeminfo >"$artifacts/systeminfo.txt"
if ! find_output; then
    ctl output create headless HEADLESS-1 >"$artifacts/output-create.txt" || die 'Could not request headless output.'
    case $(<"$artifacts/output-create.txt") in
        ok|'Name already taken') ;;
        *) die 'Headless output creation rejected; see output-create.txt.' ;;
    esac
    poll 15 find_output
fi
monitor_id=$(jq -er --arg output "$output" '.[] | select(.name == $output) | .id | numbers' "$artifacts/monitors.json")
snapshot() {
    local label=$1 query
    same_instance || die 'Compositor PID or socket identity changed.'
    for query in monitors workspaces clients configerrors; do
        ctl -j "$query" >"$artifacts/$label.$query.json"
    done
    ctl -j plugin list >"$artifacts/$label.plugins.json"
    # This Hyprland revision may include an empty string for a clean config.
    jq -e 'type == "array" and all(.[]; . == "")' "$artifacts/$label.configerrors.json" >/dev/null ||
        die 'Lua config has errors; see configerrors artifact.'
}
snapshot boot
jq -e 'type == "array" and length == 0' "$artifacts/boot.plugins.json" >/dev/null || die 'Baseline already has a plugin loaded.'

start_foot() {
    local app=$1
    # The inner Bash reads its own positional argument.
    # shellcheck disable=SC2016
    setsid foot --config=/dev/null --app-id="$app" --title="$app" --font=monospace:size=12 \
        bash -c 'printf "\033[2J\033[H%s\n" "$1"; exec sleep infinity' bash "$app" \
        >"$artifacts/$app.log" 2>&1 &
    foot_pid=$!
    pids+=("$foot_pid")
}
mapped() {
    local app=$1 pid=$2
    kill -0 "$pid" 2>/dev/null || die "Foot exited: $app"
    ctl -j clients >"$artifacts/$app.clients.json" &&
        jq -e --arg app "$app" --argjson pid "$pid" --argjson monitor "$monitor_id" \
            'any(.[]; .mapped == true and .visible == true and .xwayland == false and
                .monitor == $monitor and .pid == $pid and .initialClass == $app)' \
            "$artifacts/$app.clients.json" >/dev/null
}
capture() {
    local label=$1
    same_instance || die 'Compositor PID or socket identity changed.'
    timeout --kill-after=1s 12s grim -o "$output" "$artifacts/$label.png" >"$artifacts/$label.grim.log" 2>&1 ||
        die 'Screencopy failed; see grim log.'
    [[ -s $artifacts/$label.png ]] || die 'No frame was written.'
    same_instance || die 'Compositor PID or socket identity changed during capture.'
}

phase=baseline-frame
start_foot hymission-smoke-before
before_pid=$foot_pid
poll 20 mapped hymission-smoke-before "$before_pid"
capture before
snapshot before
jq -e 'type == "array" and length == 0' "$artifacts/before.plugins.json" >/dev/null || die 'Baseline is not plugin-free.'
if [[ $preflight == --preflight ]]; then
    phase='preflight-passed'
    exit 0
fi

phase='plugin-load'
same_instance || die 'Compositor PID or socket identity changed before load.'
# Give plugin init its own (longer, still bounded) IPC deadline.
timeout --kill-after=1s 25s "$hyprctl" -i "$signature" plugin load "$plugin" >"$artifacts/plugin-load.txt" ||
    die 'Plugin load command failed.'
[[ $(<"$artifacts/plugin-load.txt") == ok ]] || die 'Plugin load rejected; see plugin-load.txt.'
resident() {
    jq -e 'any(.[]; .name == "hymission")' "$1" >/dev/null || die 'hymission is not resident.'
}
snapshot loaded
resident "$artifacts/loaded.plugins.json"
ctl hymission-overview-state >"$artifacts/loaded.overview.json"
jq -e '.version == 1 and .initError == "" and .active == false' "$artifacts/loaded.overview.json" >/dev/null ||
    die 'Plugin loaded but Overview did not initialize cleanly.'

phase=post-load-frame
start_foot hymission-smoke-after
after_pid=$foot_pid
poll 20 mapped hymission-smoke-after "$after_pid"
capture after
if cmp -s -- "$artifacts/before.png" "$artifacts/after.png"; then
    die 'The captured frame did not change after mapping the second client.'
fi
snapshot after
resident "$artifacts/after.plugins.json"
phase=passed
