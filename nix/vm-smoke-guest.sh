# shellcheck shell=bash
# Body for pkgs.writeShellApplication; also runnable with bash.
set -euo pipefail
set +m
umask 077

if (( $# < 4 || $# > 5 )) || { (( $# == 5 )) && [[ $5 != --preflight && $5 != --behavior ]]; }; then
    printf 'Usage: %s HYPRLAND_PACKAGE PLUGIN_SO LUA_CONFIG ARTIFACT_DIR [--preflight|--behavior]\n' "$0" >&2
    exit 2
fi
mode=${5-}
mkdir -p -- "$4"
artifacts=$(mktemp -d -- "$(realpath -e -- "$4")/hymission-smoke.XXXXXXXX")
printf 'Smoke artifacts: %s\n' "$artifacts"
exec 3>&2
exec >"$artifacts/smoke.log" 2>&1

sandbox=
pids=()
phase=setup
cleanup() {
    local rc=$? pid instance log shutdown_status alive deadline
    trap - EXIT
    trap '' INT TERM HUP
    set +e
    # Optional strict probe: let clients disconnect before native shutdown and
    # propagate failures after the scenario's own assertions have passed.
    if (( rc == 0 )) && [[ ${HYMISSION_VM_CHECK_SHUTDOWN:-0} == 1 && -n ${compositor:-} ]]; then
        for pid in "${pids[@]}"; do
            if [[ $pid != "$compositor" ]]; then kill -TERM -- "-$pid" 2>/dev/null; fi
        done
        deadline=$((SECONDS + 4))
        while (( SECONDS < deadline )); do
            alive=0
            for pid in "${pids[@]}"; do
                if [[ $pid != "$compositor" ]] && kill -0 "$pid" 2>/dev/null; then alive=1; fi
            done
            if (( alive == 0 )); then break; fi
            sleep 0.1
        done
        kill -TERM "$compositor" 2>/dev/null
        deadline=$((SECONDS + 10))
        while kill -0 "$compositor" 2>/dev/null && (( SECONDS < deadline )); do sleep 0.1; done
        if kill -0 "$compositor" 2>/dev/null; then
            shutdown_status=124
        else
            wait "$compositor"
            shutdown_status=$?
        fi
        printf 'exit=%s\n' "$shutdown_status" >"$artifacts/compositor-shutdown.txt"
        if (( shutdown_status != 0 )); then
            printf 'ERROR: compositor shutdown exited with status %s\n' "$shutdown_status" >&2
            rc=1
            phase='compositor-shutdown'
        fi
    elif [[ -n ${compositor:-} ]]; then
        # This lane tests a running compositor and, in behavior mode, plugin unload.
        # Do not exercise native teardown accidentally when disposing of the guest.
        # That has its own probe because the pinned guest stack can crash even
        # without the plugin during Hyprland's normal renderer shutdown.
        if kill -KILL "$compositor" 2>/dev/null; then
            printf 'mode=disposable-guest\n' >"$artifacts/compositor-shutdown.txt"
        elif (( rc == 0 )); then
            printf 'ERROR: compositor already exited before disposal\n' >&2
            rc=1
            phase='compositor-before-disposal'
        fi
    fi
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
if [[ $mode != --preflight ]]; then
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

phase='baseline-output'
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

phase='baseline-frame'
start_foot hymission-smoke-before
before_pid=$foot_pid
poll 20 mapped hymission-smoke-before "$before_pid"
capture before
snapshot before
jq -e 'type == "array" and length == 0' "$artifacts/before.plugins.json" >/dev/null || die 'Baseline is not plugin-free.'
if [[ $mode == --preflight ]]; then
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

phase='post-load-frame'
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
[[ $mode == --behavior ]] || exit 0

# Lua mode does not register hymission:* legacy dispatchers. Use the pinned
# compositor's eval IPC and check its reply (hyprctl can exit 0 on rejection).
evaluate() {
    local label=$1 code=$2 reply=$artifacts/$1.eval.txt
    same_instance || die 'Compositor PID or socket identity changed.'
    printf 'eval (%s): %s\n' "$label" "$code"
    ctl eval "$code" >"$reply" && [[ $(<"$reply") == ok ]] ||
        die "Lua eval rejected; see $label.eval.txt."
}
query_matches() {
    local label=$1 query=$2 file=$artifacts/$1.json
    shift 2
    same_instance || die 'Compositor PID or socket identity changed.'
    ctl -j "$query" >"$file" && jq -e "$@" "$file" >/dev/null
}

phase='behavior-overview'
# Keep the fixture in a stable tiled layout. Apply runtime settings only after
# plugin load, when the plugin's Lua namespace/config keys exist.
evaluate overview-config 'hl.config({general={layout="dwindle"},input={follow_mouse=1},plugin={hymission={overview_focus_follows_mouse=1,vim_keys=1}}})'
fixture_geometry() {
    jq -S --argjson before "$before_pid" --argjson after "$after_pid" '
        [.[] | select(.pid == $before or .pid == $after) |
            {address, at, size, monitor, workspace: .workspace.id, mapped, floating}] | sort_by(.address)
    ' "$1"
}
ctl -j clients >"$artifacts/overview-baseline.clients.json"
fixture_geometry "$artifacts/overview-baseline.clients.json" >"$artifacts/overview-baseline.geometry.json"
jq -e 'length == 2 and all(.[]; .mapped and (.floating == false)) and
    .[0].workspace == .[1].workspace and .[0].monitor == .[1].monitor' \
    "$artifacts/overview-baseline.geometry.json" >/dev/null || die 'Expected two tiled fixtures on the same workspace.'
fixture_addresses=$(jq -c '[.[].address]' "$artifacts/overview-baseline.geometry.json")
base_ws=$(jq -er '.[0].workspace | numbers' "$artifacts/overview-baseline.geometry.json")
assert_geometry() {
    local label=$1
    ctl -j clients >"$artifacts/$label.clients.json"
    fixture_geometry "$artifacts/$label.clients.json" >"$artifacts/$label.geometry.json"
    cmp -s -- "$artifacts/overview-baseline.geometry.json" "$artifacts/$label.geometry.json" ||
        die "Native fixture geometry changed; see $label.geometry.json."
}
wait_overview() {
    # jq resolves the --argjson variable, not Bash.
    # shellcheck disable=SC2016
    poll 8 query_matches "$1" hymission-overview-state --argjson fixtures "$fixture_addresses" '
        .version == 1 and .initError == "" and .active == true and .phase == "active" and
        .window_layout_scope == "workspace" and ([.windows[].address] | sort) == $fixtures and
        all(.windows[]; .contentGeometry.width > 0 and .contentGeometry.height > 0)'
}
wait_closed() {
    poll 8 query_matches "$1" hymission-overview-state '
        .version == 1 and .initError == "" and .active == false and .phase == "inactive" and .windows == []'
}
evaluate overview-open 'hl.plugin.hymission.open("onlycurrentworkspace")'
wait_overview overview-open
assert_geometry overview-open
capture overview
assert_geometry overview-rendered
evaluate overview-close 'hl.plugin.hymission.close()'
wait_closed overview-close
assert_geometry overview-close

phase='behavior-switch'
# Use IPC only, without pressing a release modifier. The state endpoint does
# not currently expose the selection; live focus on these tiled fixtures does.
evaluate switch-config 'hl.config({plugin={hymission={toggle_switch_mode=1,switch_toggle_auto_next=0}}})'
evaluate switch-open 'hl.plugin.hymission.toggle("onlycurrentworkspace")'
wait_overview switch-open
# shellcheck disable=SC2016
poll 8 query_matches switch-open.activewindow activewindow --argjson fixtures "$fixture_addresses" '
    .address as $address | ($fixtures | index($address)) != null'
initial_focus=$(jq -er '.address' "$artifacts/switch-open.activewindow.json")
other_focus=$(jq -er --arg initial "$initial_focus" '.[] | select(. != $initial)' <<<"$fixture_addresses")
check_switch() {
    local label=$1 args=$2 expected=$3
    evaluate "$label" "hl.plugin.hymission.toggle(\"$args\")"
    wait_overview "$label"
    # shellcheck disable=SC2016
    poll 8 query_matches "$label.activewindow" activewindow --arg expected "$expected" '.address == $expected'
}
check_switch switch-next onlycurrentworkspace "$other_focus"
check_switch switch-wrap onlycurrentworkspace "$initial_focus"
check_switch switch-reverse onlycurrentworkspace,reverse "$other_focus"
evaluate switch-close 'hl.plugin.hymission.close()'
wait_closed switch-close
assert_geometry switch-close

phase='behavior-stage'
poll 8 query_matches stage-initial hymission-stage-state '.visible == false and .visibility_progress == 0'
# The fixture has no inactive populated workspace. Expose a synthetic card.
evaluate stage-config 'hl.config({plugin={hymission={stage_empty_slots=3}}})'
evaluate stage-show 'hl.plugin.hymission.stage_toggle()'
poll 8 query_matches stage-shown hymission-stage-state '
    .captureVersion == 1 and .hooks_ready == true and .enabled == true and .error == "" and
    .visible == true and .visibility_progress == 1'
ctl -j hymission-stage-region "$output" >"$artifacts/stage-shown.region.json"
jq -e --arg output "$output" '.visible == true and .monitor == $output and .width > 0 and .height > 0' \
    "$artifacts/stage-shown.region.json" >/dev/null || die 'Visible Stage did not reserve a region on the fixture output.'
evaluate stage-hide 'hl.plugin.hymission.stage_toggle()'
poll 8 query_matches stage-hidden hymission-stage-state '.visible == false and .visibility_progress == 0'
ctl -j hymission-stage-region "$output" >"$artifacts/stage-hidden.region.json"
jq -e '. == null' "$artifacts/stage-hidden.region.json" >/dev/null || die 'Hidden Stage still reports a region.'

phase='behavior-tiles'
# Use two reserved numeric IDs on the isolated smoke compositor. 91 (right)
# sorts between the fixture workspace and 92 (hidden, owned by the left tile).
(( base_ws > 0 && base_ws < 91 )) || die 'Tiles fixture requires an initial workspace numbered 1–90.'
evaluate tiles-config 'hl.config({input={follow_mouse=0},binds={workspace_back_and_forth=false},plugin={hymission={tiles_enabled=1,tile_min_width=120}}})'
evaluate tiles-add 'hl.plugin.hymission.tile_add({workspace="91"})'
check_tiles() {
    local label=$1 left=$2 focus_index=$3
    # shellcheck disable=SC2016
    poll 8 query_matches "$label" hymission-tiles-state --arg output "$output" \
        --argjson left "$left" --argjson focus "$focus_index" '
        .version == 1 and .backend == "plugin" and .enabled == true and .initError == "" and
        (.monitors | map(select(.name == $output)) | first | .tiles |
            length == 2 and .[0].id != .[1].id and .[0].x < .[1].x and all(.[]; .width > 0 and .height > 0) and
            [.[].activeWorkspace.id] == [$left,91] and [.[].focused] == [($focus == 0),($focus == 1)])'
}
check_tiles tiles-added "$base_ws" 1
evaluate tiles-focus-left 'hl.plugin.hymission.tile_focus("left")'
check_tiles tiles-focused-left "$base_ws" 0
evaluate tiles-adopt 'hl.workspace_rule({workspace="92",persistent=true}); hl.dispatch(hl.dsp.focus({workspace="92"}))'
check_tiles tiles-adopted 92 0
evaluate tiles-return "hl.dispatch(hl.dsp.focus({workspace=\"$base_ws\"}))"
check_tiles tiles-returned "$base_ws" 0
evaluate tiles-relative 'hl.dispatch(hl.dsp.focus({workspace="m+1"}))'
check_tiles tiles-relative 92 0
poll 8 query_matches tiles-relative.activeworkspace activeworkspace '.id == 92'
# Stable tile IDs (per output) prove that navigation did not replace either slot.
for label in tiles-added tiles-relative; do
    jq -c --arg output "$output" '.monitors[] | select(.name == $output) | [.tiles[].id]' \
        "$artifacts/$label.json" >"$artifacts/$label.ids.json"
done
cmp -s -- "$artifacts/tiles-added.ids.json" "$artifacts/tiles-relative.ids.json" || die 'Tile IDs changed during navigation.'
# Compare logical state, not publication counters or transient render offsets.
tile_state() {
    local label=$1
    shift
    same_instance || die 'Compositor PID or socket identity changed.'
    ctl -j hymission-tiles-state >"$artifacts/$label.json" || return 1
    # shellcheck disable=SC2016
    jq -eS --arg output "$output" '
        select(.version == 1 and .backend == "plugin" and .enabled and .initError == "") |
        .monitors[] | select(.name == $output) | [.tiles[] | del(.renderOffset)]
    ' "$artifacts/$label.json" >"$artifacts/$label.normalized.json" || return 1
    jq -e "$@" "$artifacts/$label.normalized.json" >/dev/null
}
expect_tiles() {
    local label=$1 baseline=$2 transform=$3
    jq -S "$transform" "$artifacts/$baseline.normalized.json" >"$artifacts/$label.expected.json"
    # shellcheck disable=SC2016
    poll 8 tile_state "$label" --slurpfile expected "$artifacts/$label.expected.json" '. == $expected[0]'
}
reject_tile_eval() {
    local label=$1 code=$2 reason=$3 reply=$artifacts/$1.eval.txt status=0
    # The pinned hyprctl returns 7 for an IPC reply beginning with error:.
    same_instance || die 'Compositor PID or socket identity changed.'
    printf 'eval (expect rejection, %s): %s\n' "$label" "$code"
    ctl eval "$code" >"$reply" || status=$?
    [[ $status == 7 && $(<"$reply") == "error: $reason" ]] ||
        die "Expected Lua rejection ($reason); see $label.eval.txt (exit $status)."
}

phase='behavior-tl-01'
poll 8 tile_state tl01-before 'length == 2'
evaluate tl01-third 'hl.plugin.hymission.tile_add({workspace="93"})'
# The focused left slot splits in half, with the new slot inserted before 91.
# shellcheck disable=SC2016
poll 8 tile_state tl01-third --slurpfile before "$artifacts/tl01-before.normalized.json" '
    $before[0] as [$left, $right] |
    length == 3 and .[2] == $right and ([.[].id] | unique | length) == 3 and
    .[0] == ($left | .width /= 2 | .focused = false) and
    (.[1] | .focused and .activeWorkspace.id == 93 and
        .x == ($left.x + $left.width / 2) and .width == ($left.width / 2) and
        .y == $left.y and .height == $left.height)'
poll 8 query_matches tl01-third.activeworkspace activeworkspace '.id == 93'
reject_tile_eval tl01-fourth 'hl.plugin.hymission.tile_add({workspace="94"})' 'at most three tiles per monitor'
expect_tiles tl01-fourth tl01-third '.'
poll 8 query_matches tl01-fourth.activeworkspace activeworkspace '.id == 93'

phase='behavior-tl-02'
# The middle slot defaults to its right neighbor; explicitly take 16 logical
# pixels from the left instead. Assert the divider moves and the right is fixed.
evaluate tl02-resize 'hl.plugin.hymission.tile_resize({delta="+16px",neighbor="left"})'
expect_tiles tl02-resize tl01-third '.[0].width -= 16 | .[1].x -= 16 | .[1].width += 16'
reject_tile_eval tl02-invalid 'hl.plugin.hymission.tile_resize({width="200px",delta="+16px"})' 'specify width or delta'
expect_tiles tl02-invalid tl02-resize '.'
poll 8 query_matches tl02-invalid.activeworkspace activeworkspace '.id == 93'

phase='behavior-tl-03'
evaluate tl03-focus-right 'hl.plugin.hymission.tile_focus("right")'
expect_tiles tl03-focus-right tl02-resize '.[1].focused = false | .[2].focused = true'
evaluate tl03-right-edge 'hl.plugin.hymission.tile_focus("right")'
expect_tiles tl03-right-edge tl03-focus-right '.'
poll 8 query_matches tl03-right-edge.activeworkspace activeworkspace '.id == 91'
evaluate tl03-focus-left 'hl.plugin.hymission.tile_focus("left"); hl.plugin.hymission.tile_focus("left")'
expect_tiles tl03-focus-left tl02-resize '.[0].focused = true | .[1].focused = false'
evaluate tl03-left-edge 'hl.plugin.hymission.tile_focus("left")'
expect_tiles tl03-left-edge tl03-focus-left '.'
poll 8 query_matches tl03-left-edge.activeworkspace activeworkspace '.id == 92'

# Activate the populated workspace within the left slot and use the actual
# focused fixture for the move; native focus restoration may choose either one.
evaluate tl03-source "hl.dispatch(hl.dsp.focus({workspace=\"$base_ws\"}))"
# shellcheck disable=SC2016
poll 8 tile_state tl03-source --argjson base "$base_ws" '
    [.[].activeWorkspace.id] == [$base,93,91] and [.[].focused] == [true,false,false]'
# shellcheck disable=SC2016
poll 8 query_matches tl03-source.activewindow activewindow --argjson fixtures "$fixture_addresses" --argjson base "$base_ws" '
    .address as $address | .workspace.id == $base and ($fixtures | index($address)) != null'
moved_fixture=$(jq -er '.address' "$artifacts/tl03-source.activewindow.json")
check_tile_clients() {
    # Match the original clients by address and PID, including the hidden one.
    # shellcheck disable=SC2016
    poll 8 query_matches "$1.clients" clients --slurpfile original "$artifacts/overview-baseline.clients.json" \
        --argjson fixtures "$fixture_addresses" --arg moved "$moved_fixture" \
        --argjson base "$base_ws" --argjson monitor "$monitor_id" '
        [.[] | select(.address as $address | $fixtures | index($address) != null)] as $clients |
        ($clients | length) == 2 and ($clients | all(.[];
            . as $client | .mapped and .monitor == $monitor and
            .workspace.id == (if .address == $moved then 93 else $base end) and
            any($original[0][]; .address == $client.address and .pid == $client.pid)))'
}
evaluate tl03-move 'hl.plugin.hymission.tile_move_window("right")'
expect_tiles tl03-move tl03-source '.[0].focused = false | .[1].focused = true'
# shellcheck disable=SC2016
poll 8 query_matches tl03-move.activewindow activewindow --arg moved "$moved_fixture" '.address == $moved and .workspace.id == 93'
check_tile_clients tl03-move

# Remove the occupied middle slot. Its window must stay on the now-hidden 93,
# while the left survivor takes its allocation and focus, not the right slot.
evaluate tl03-remove-middle 'hl.plugin.hymission.tile_remove()'
# shellcheck disable=SC2016
expect_tiles tl03-remove-middle tl03-move '.[1].width as $width | .[0].width += $width | .[0].focused = true | del(.[1])'
# shellcheck disable=SC2016
poll 8 query_matches tl03-remove-middle.activeworkspace activeworkspace --argjson base "$base_ws" '.id == $base'
check_tile_clients tl03-remove-middle
evaluate tl03-final-focus 'hl.plugin.hymission.tile_focus("right")'
expect_tiles tl03-final-focus tl03-remove-middle '.[0].focused = false | .[1].focused = true'
evaluate tl03-collapse 'hl.plugin.hymission.tile_remove()'
# shellcheck disable=SC2016
expect_tiles tl03-collapse tl03-final-focus '.[1].width as $width | .[0].width += $width | .[0].focused = true | del(.[1])'
check_tile_clients tl03-collapse
reject_tile_eval tl03-last 'hl.plugin.hymission.tile_remove()' 'cannot remove the last tile'
expect_tiles tl03-last tl03-collapse '.'
# shellcheck disable=SC2016
poll 8 query_matches tl03-last.activeworkspace activeworkspace --argjson base "$base_ws" '.id == $base'
check_tile_clients tl03-last

snapshot behavior-final
resident "$artifacts/behavior-final.plugins.json"
phase='behavior-passed'
