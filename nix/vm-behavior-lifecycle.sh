# shellcheck shell=bash
# Appended only to the private VM smoke body, after the behavior fixtures.
phase='lifecycle-capture-leases'
lifecycle_reply() {
    local label=$1 expected_status=$2 expected=$3 status=0 reply=$artifacts/$1.reply.txt
    shift 3
    same_instance || die 'Compositor PID or socket identity changed.'
    printf 'IPC (%s): %s\n' "$label" "$*"
    ctl "$@" >"$reply" || status=$?
    printf '%s\n' "$status" >"$artifacts/$label.status.txt"
    [[ $status == "$expected_status" && $(<"$reply") == "$expected" ]] ||
        die "Expected status $expected_status and reply '$expected'; see $label artifacts (exit $status)."
}

# Pass the command, action and token as separate argv words. Hyprctl returns
# 7 for replies starting with error:, including the plugin's usage errors.
lease_token='vm.Lease-01_A'
other_token='vm.Lease-02_B'
printf -v max_token '%0128d' 0
for lease in hymission-raw-window-render hymission-capture-input; do
    usage='error: usage: begin|end <token>'
    lifecycle_reply "$lease.invalid-action" 7 "$usage" "$lease" renew "$lease_token"
    lifecycle_reply "$lease.missing-token" 7 "$usage" "$lease" begin
    lifecycle_reply "$lease.invalid-token" 7 "$usage" "$lease" begin 'bad:token'
    lifecycle_reply "$lease.long-token" 7 "$usage" "$lease" begin "${max_token}0"
    lifecycle_reply "$lease.max-begin" 0 ok "$lease" begin "$max_token"
    lifecycle_reply "$lease.max-end" 0 ok "$lease" end "$max_token"
done

lease=hymission-raw-window-render
raw_busy='error: raw window render already active'
raw_mismatch='error: raw window render token mismatch'
lifecycle_reply raw-begin 0 ok "$lease" begin "$lease_token"
lifecycle_reply raw-nest 0 ok "$lease" begin "$lease_token"
lifecycle_reply raw-wrong-begin 7 "$raw_busy" "$lease" begin "$other_token"
lifecycle_reply raw-wrong-end 7 "$raw_mismatch" "$lease" end "$other_token"
lifecycle_reply raw-unwind 0 ok "$lease" end "$lease_token"
lifecycle_reply raw-still-owned 7 "$raw_busy" "$lease" begin "$other_token"
lifecycle_reply raw-release 0 ok "$lease" end "$lease_token"
lifecycle_reply raw-inactive-end 7 "$raw_mismatch" "$lease" end "$lease_token"
lifecycle_reply raw-new-owner 0 ok "$lease" begin "$other_token"
lifecycle_reply raw-restored 0 ok "$lease" end "$other_token"

lease=hymission-capture-input
lifecycle_reply input-begin 0 ok "$lease" begin "$lease_token"
lifecycle_reply input-renew 0 ok "$lease" begin "$lease_token"
lifecycle_reply input-wrong-begin 7 'error: capture input suppression already active' "$lease" begin "$other_token"
lifecycle_reply input-wrong-end 7 'error: capture input suppression token mismatch' "$lease" end "$other_token"
lifecycle_reply input-release 0 ok "$lease" end "$lease_token"
# One end suffices after renewal, and an end with no live lease is a no-op.
lifecycle_reply input-inactive-end 0 ok "$lease" end "$other_token"
lifecycle_reply input-new-owner 0 ok "$lease" begin "$other_token"
lifecycle_reply input-restored 0 ok "$lease" end "$other_token"

phase='lifecycle-reload'
lifecycle_reply lifecycle-reload 0 ok reload full-reset
snapshot lifecycle-reloaded
resident "$artifacts/lifecycle-reloaded.plugins.json"
wait_closed lifecycle-reloaded.overview
# This config key and these functions must be available in the new Lua state.
evaluate lifecycle-config 'hl.config({plugin={hymission={overview_focus_follows_mouse=1}}})'
evaluate lifecycle-reload-open 'hl.plugin.hymission.open("forceall")'
lifecycle_overview() {
    # shellcheck disable=SC2016
    poll 8 query_matches "$1" hymission-overview-state --argjson addresses "$2" '
        .version == 1 and .initError == "" and .active == true and .phase == "active" and
        .window_layout_scope == "all" and ([.windows[].address] | sort) == $addresses and
        all(.windows[]; .contentGeometry.width > 0 and .contentGeometry.height > 0)'
}
lifecycle_overview lifecycle-reload-open "$fixture_addresses"
evaluate lifecycle-reload-close 'hl.plugin.hymission.close()'
wait_closed lifecycle-reload-close

phase='lifecycle-window-close'
# TL-03 left one original window on hidden workspace 93. Close that fixture
# through its Wayland disconnect while broad Overview has both addresses.
# shellcheck disable=SC2016
removed_pid=$(jq -er --arg address "$moved_fixture" '.[] | select(.address == $address) | .pid | numbers' \
    "$artifacts/overview-baseline.clients.json")
[[ $removed_pid == "$before_pid" || $removed_pid == "$after_pid" ]] || die 'Expected an original foot fixture PID.'
# shellcheck disable=SC2016
survivor_addresses=$(jq -c --arg address "$moved_fixture" 'map(select(. != $address))' <<<"$fixture_addresses")
evaluate lifecycle-reconcile-open 'hl.plugin.hymission.open("forceall")'
lifecycle_overview lifecycle-reconcile-before "$fixture_addresses"
kill -TERM "$removed_pid" || die 'Could not close the moved fixture.'
# Test the public, selectable window list, not the lifetime of fade textures.
lifecycle_overview lifecycle-reconcile-after "$survivor_addresses"
# shellcheck disable=SC2016
poll 8 query_matches lifecycle-disconnected.clients clients --arg removed "$moved_fixture" \
    'all(.[]; .address != $removed or .mapped == false)'
evaluate lifecycle-reconcile-close 'hl.plugin.hymission.close()'
wait_closed lifecycle-reconcile-close

phase='lifecycle-unload'
snapshot lifecycle-before-unload
resident "$artifacts/lifecycle-before-unload.plugins.json"
lifecycle_native_state() {
    local label=$1
    ctl -j getoption input:follow_mouse >"$artifacts/$label.follow-mouse.json"
    ctl -j getoption animations:enabled >"$artifacts/$label.animations.json"
    # Compare native values/work area, not focus, refresh rates or IPC counters.
    # shellcheck disable=SC2016
    jq -eS --arg output "$output" --slurpfile mouse "$artifacts/$label.follow-mouse.json" \
        --slurpfile animations "$artifacts/$label.animations.json" '
        .[] | select(.name == $output) |
        {name, x, y, width, height, scale, transform, reserved,
         followMouse: ($mouse[0].int | numbers), animationsEnabled: ($animations[0].bool | booleans)}
    ' "$artifacts/$label.monitors.json" >"$artifacts/$label.native.json"
}
lifecycle_native_state lifecycle-before-unload
evaluate lifecycle-unload-open 'hl.plugin.hymission.open("forceall")'
lifecycle_overview lifecycle-unload-open "$survivor_addresses"
# Leave an active Overview and a pending raw-render timer for teardown.
lifecycle_reply lifecycle-unload-pending 0 ok hymission-raw-window-render begin "$lease_token"
lifecycle_reply lifecycle-unload 0 ok plugin unload "$plugin"
snapshot lifecycle-unloaded
jq -e 'type == "array" and length == 0' "$artifacts/lifecycle-unloaded.plugins.json" >/dev/null ||
    die 'Expected no resident plugins after unload.'
lifecycle_native_state lifecycle-unloaded
diff -u -- "$artifacts/lifecycle-before-unload.native.json" "$artifacts/lifecycle-unloaded.native.json" \
    >"$artifacts/lifecycle-unload.native.diff" || die 'Native settings or output work area changed; see lifecycle-unload.native.diff.'

phase='lifecycle-post-unload-frame'
capture lifecycle-unloaded
start_foot hymission-smoke-post-unload
poll 20 mapped hymission-smoke-post-unload "$foot_pid"
capture lifecycle-post-unload
if cmp -s -- "$artifacts/lifecycle-unloaded.png" "$artifacts/lifecycle-post-unload.png"; then
    die 'The captured frame did not change after mapping the third client.'
fi
snapshot lifecycle-post-unload
jq -e 'type == "array" and length == 0' "$artifacts/lifecycle-post-unload.plugins.json" >/dev/null ||
    die 'A plugin appeared after the third client mapped.'
same_instance || die 'Compositor PID or socket identity changed after unload.'
phase='behavior-passed'
