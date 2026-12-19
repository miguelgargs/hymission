//! Pure Overview policy. Callers supply compositor state and perform the resulting actions.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Default,
    OnlyCurrentWorkspace,
    ForceAll,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CollectionPolicy {
    pub only_active_workspace: bool,
    pub only_active_monitor: bool,
    pub include_special: bool,
}

impl Scope {
    /// OV-02; `src/overview_controller.cpp`, collection policy for a requested scope.
    pub fn collection_policy(self, configured: CollectionPolicy) -> CollectionPolicy {
        match self {
            Self::Default => configured,
            Self::OnlyCurrentWorkspace => CollectionPolicy {
                only_active_workspace: true,
                only_active_monitor: true,
                include_special: false,
            },
            Self::ForceAll => CollectionPolicy {
                only_active_workspace: false,
                only_active_monitor: false,
                include_special: true,
            },
        }
    }
}

fn trim_ascii(value: &str) -> &str {
    value.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c'))
}

/// OV-01; `src/overview_controller.cpp::parseScopeOverride` (explicit open).
pub fn parse_scope(value: &str) -> Option<Scope> {
    match trim_ascii(value) {
        "" => Some(Scope::Default),
        "onlycurrentworkspace" => Some(Scope::OnlyCurrentWorkspace),
        "forceall" | "all" => Some(Scope::ForceAll),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ToggleArguments {
    pub scope: Scope,
    pub reverse: bool,
}

/// OV-01/06; `src/overview_logic.cpp::parseToggleArguments`. Unlike `open`,
/// toggle does not accept `all` as an alias.
pub fn parse_toggle_arguments(value: &str) -> Option<ToggleArguments> {
    let mut args = ToggleArguments::default();
    let value = trim_ascii(value);
    if value.is_empty() {
        return Some(args);
    }
    for token in value.split(',').map(trim_ascii) {
        match token {
            "reverse" if !args.reverse => args.reverse = true,
            "onlycurrentworkspace" if args.scope == Scope::Default => {
                args.scope = Scope::OnlyCurrentWorkspace;
            }
            "forceall" if args.scope == Scope::Default => args.scope = Scope::ForceAll,
            _ => return None,
        }
    }
    Some(args)
}

/// OV-05; `src/overview_logic.hpp::resolveConfirmedExitFocus`.
pub fn resolve_confirmed_exit_focus<T>(
    selected: Option<T>,
    preferred: Option<T>,
    original: Option<T>,
    activate_selection: bool,
) -> Option<T> {
    if activate_selection && selected.is_some() {
        selected
    } else {
        preferred.or(original)
    }
}

/// OV-05; `src/overview_logic.hpp::resolveGestureExitFocus`.
/// Mapping gates priority restoration, not the final fallback handle.
pub fn resolve_gesture_exit_focus<T>(
    original: Option<T>,
    preferred: Option<T>,
    restores_focus: bool,
    original_mapped: bool,
) -> Option<T> {
    if restores_focus && original_mapped && original.is_some() {
        original
    } else {
        preferred.or(original)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceSwitchRoute {
    Native,
    Transition,
    Block,
}

/// WS-01; combines `allowsWorkspaceSwitchInOverview` and
/// `shouldBlockWorkspaceSwitchInOverview` in `src/overview_controller.cpp`.
/// Applies to ordinary routes, not special tile or strip activation paths.
pub fn workspace_switch_route(
    policy: CollectionPolicy,
    overview_visible: bool,
    session_locked: bool,
    keeps_overview: bool,
) -> WorkspaceSwitchRoute {
    if !overview_visible || session_locked {
        WorkspaceSwitchRoute::Native
    } else if !policy.only_active_workspace {
        WorkspaceSwitchRoute::Block
    } else if keeps_overview {
        WorkspaceSwitchRoute::Transition
    } else {
        WorkspaceSwitchRoute::Native
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceChangeAction {
    Ignore,
    Rebuild,
    Abort,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceChangeContext {
    pub overview_visible: bool,
    pub applying_transition_commit: bool,
    pub transition_active: bool,
    pub closing: bool,
    /// A change from live focus or the strip is treated as internal.
    pub internal_focus_or_strip_change: bool,
    pub allows_workspace_switch: bool,
}

/// WS-01; `src/overview_logic.cpp::resolveOverviewWorkspaceChangeAction`.
pub fn workspace_change_action(ctx: WorkspaceChangeContext) -> WorkspaceChangeAction {
    if !ctx.overview_visible || ctx.applying_transition_commit || ctx.closing {
        WorkspaceChangeAction::Ignore
    } else if ctx.transition_active
        || ctx.internal_focus_or_strip_change
        || ctx.allows_workspace_switch
    {
        WorkspaceChangeAction::Rebuild
    } else {
        WorkspaceChangeAction::Abort
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripEmptyMode {
    Existing,
    Continuous,
}

/// WS-02; `src/overview_logic.cpp::expandWorkspaceStripWorkspaceIds`.
/// Continuous mode inserts only the first positive missing ID per gap;
/// the caller handles the trailing new-workspace card separately.
pub fn expand_workspace_strip_ids(ids: &[i64], mode: StripEmptyMode) -> Vec<i64> {
    let mut sorted = ids.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    if mode == StripEmptyMode::Existing {
        return sorted;
    }
    let mut expanded = Vec::with_capacity(sorted.len());
    for (index, &id) in sorted.iter().enumerate() {
        expanded.push(id);
        if let Some(&next) = sorted.get(index + 1) {
            // A strictly greater successor guarantees id + 1 is representable.
            if id >= 1 && next > id + 1 {
                expanded.push(id + 1);
            }
        }
    }
    expanded
}

/// WS-03; ordinary Overview transition release in `src/overview_controller.cpp`
/// (the `TimedCommit`/`TimedRevert` decision). Gesture distance must be positive;
/// `average_visual_speed` is measured in transition rather than input units.
pub fn workspace_swipe_commits(
    gesture_delta: f64,
    gesture_distance: f64,
    cancel_ratio: f64,
    force_speed: f64,
    transition_distance: f64,
    average_visual_speed: f64,
    cancelled: bool,
) -> bool {
    let visual_speed_threshold = force_speed * (transition_distance / gesture_distance);
    !(cancelled
        || (gesture_delta.abs() < gesture_distance * cancel_ratio.clamp(0.0, 1.0)
            && (force_speed == 0.0 || average_visual_speed < visual_speed_threshold))
        || gesture_delta.abs() < 2.0)
}

/// WS-05; `src/overview_logic.cpp::resolveOverviewGestureCommit`.
/// Speed is positive in the intended direction (opening or closing).
pub fn overview_gesture_commits(
    opening: bool,
    openness: f64,
    last_aligned_speed: f64,
    speed_threshold: f64,
    cancelled: bool,
) -> bool {
    if cancelled || (speed_threshold > 0.0 && last_aligned_speed <= -speed_threshold) {
        return false;
    }
    (speed_threshold > 0.0 && last_aligned_speed >= speed_threshold)
        || if opening {
            openness >= 0.5
        } else {
            openness <= 0.5
        }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GestureSide {
    Negative,
    Positive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VisibleGestureMode {
    CloseOnly,
    TransferCapable,
}

/// WS-06; `src/overview_logic.cpp::resolveRecommandVisibleGestureMode`.
/// Only visible-start gestures can use this transfer policy.
pub fn recommand_visible_gesture_mode(
    current_side: Option<GestureSide>,
    gesture_side: GestureSide,
) -> VisibleGestureMode {
    match current_side {
        Some(side) if side != gesture_side => VisibleGestureMode::TransferCapable,
        _ => VisibleGestureMode::CloseOnly,
    }
}

/// WS-06; `src/overview_logic.cpp::resolveRecommandGestureCommitDirection`.
/// `None` means no side is committed. A visible-start gesture's aligned speed
/// points toward hidden, so its speed polarity is opposite a hidden-start gesture.
pub fn recommand_gesture_commit_side(
    signed_progress: f64,
    opening: bool,
    last_aligned_speed: f64,
    speed_threshold: f64,
    cancelled: bool,
) -> Option<GestureSide> {
    if cancelled {
        return None;
    }
    let side = if signed_progress > 0.0001 {
        GestureSide::Positive
    } else if signed_progress < -0.0001 {
        GestureSide::Negative
    } else {
        return None;
    };
    let side_speed = if opening {
        last_aligned_speed
    } else {
        -last_aligned_speed
    };
    if speed_threshold > 0.0 && side_speed <= -speed_threshold {
        None
    } else if (speed_threshold > 0.0 && side_speed >= speed_threshold)
        || signed_progress.abs() >= 0.5
    {
        Some(side)
    } else {
        None
    }
}

/// A displayed preview rectangle in global coordinates (not native window geometry).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl PreviewRect {
    fn center(self) -> (f64, f64) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }
}

/// OV-04; `src/overview_logic.cpp::hitTest`. Overlap favors the closest center,
/// with input order breaking ties.
pub fn hit_test(rects: &[PreviewRect], x: f64, y: f64) -> Option<usize> {
    let mut best = None;
    let mut best_distance = f64::INFINITY;
    for (index, rect) in rects.iter().enumerate() {
        if !(x >= rect.x && y >= rect.y && x <= rect.x + rect.width && y <= rect.y + rect.height) {
            continue;
        }
        let (cx, cy) = rect.center();
        let (dx, dy) = (cx - x, cy - y);
        let distance = dx * dx + dy * dy;
        if best.is_none() || distance < best_distance {
            best = Some(index);
            best_distance = distance;
        }
    }
    best
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// OV-04; `src/overview_logic.cpp::chooseDirectionalNeighbor`.
/// Scores the forward half-plane with a 1.5x penalty on orthogonal displacement.
pub fn choose_directional_neighbor(
    rects: &[PreviewRect],
    current_index: usize,
    direction: Direction,
) -> Option<usize> {
    let (x, y) = rects.get(current_index)?.center();
    let mut best = None;
    let mut best_score = f64::INFINITY;
    let mut best_distance = f64::INFINITY;
    for (index, rect) in rects.iter().enumerate() {
        if index == current_index {
            continue;
        }
        let (cx, cy) = rect.center();
        let (dx, dy) = (cx - x, cy - y);
        let (primary, secondary) = match direction {
            Direction::Left => (-dx, dy),
            Direction::Right => (dx, dy),
            Direction::Up => (-dy, dx),
            Direction::Down => (dy, dx),
        };
        if primary <= 0.0 {
            continue;
        }
        let weighted_secondary = secondary.abs() * 1.5;
        let score = primary * primary + weighted_secondary * weighted_secondary;
        let distance = dx * dx + dy * dy;
        // Iteration order already favors the lowest index on an exact tie.
        if best.is_none() || score < best_score || (score == best_score && distance < best_distance)
        {
            best = Some(index);
            best_score = score;
            best_distance = distance;
        }
    }
    best
}

/// OV-04/06; `src/overview_logic.cpp::chooseCyclicIndex`.
/// Returns no new selection if the step wraps back to the current index.
pub fn choose_cyclic_index(count: usize, current_index: usize, step: i32) -> Option<usize> {
    if count < 2 || current_index >= count {
        return None;
    }
    let count = count as i128;
    let step = i128::from(step).rem_euclid(count);
    (step != 0).then(|| ((current_index as i128 + step) % count) as usize)
}

// Private ABI paired with src/rust_overview_policy.hpp.
mod bridge {
    use super::*;

    const NO_INDEX: usize = usize::MAX;
    const SELECTED: u8 = 1;
    const PREFERRED: u8 = 2;
    const ORIGINAL: u8 = 3;

    // Only candidate presence crosses the ABI; native focus handles stay in C++.
    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_overview_confirmed_exit(
        selected: bool,
        preferred: bool,
        original: bool,
        activate_selection: bool,
    ) -> u8 {
        resolve_confirmed_exit_focus(
            selected.then_some(SELECTED),
            preferred.then_some(PREFERRED),
            original.then_some(ORIGINAL),
            activate_selection,
        )
        .unwrap_or_default()
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_overview_gesture_exit(
        original: bool,
        preferred: bool,
        restores_focus: bool,
        original_mapped: bool,
    ) -> u8 {
        resolve_gesture_exit_focus(
            original.then_some(ORIGINAL),
            preferred.then_some(PREFERRED),
            restores_focus,
            original_mapped,
        )
        .unwrap_or_default()
    }

    // Nonempty ranges must be initialized, readable, and immutable for the call.
    unsafe fn borrowed_slice<'a, T>(data: *const T, len: usize) -> Option<&'a [T]> {
        if len == 0 {
            return Some(&[]);
        }
        if data.is_null() || !data.is_aligned() || len > isize::MAX as usize / size_of::<T>() {
            return None;
        }
        // SAFETY: the caller supplies live storage; the range shape is checked above.
        Some(unsafe { std::slice::from_raw_parts(data, len) })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn hymission_rust_overview_parse_toggle(
        data: *const u8,
        len: usize,
    ) -> i32 {
        // SAFETY: the C++ caller borrows its string view for this call alone.
        let Some(args) = (unsafe { borrowed_slice(data, len) })
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .and_then(parse_toggle_arguments)
        else {
            return -1;
        };
        let scope = match args.scope {
            Scope::Default => 0,
            Scope::OnlyCurrentWorkspace => 1,
            Scope::ForceAll => 2,
        };
        scope | if args.reverse { 4 } else { 0 }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn hymission_rust_overview_hit_test(
        rects: *const PreviewRect,
        len: usize,
        x: f64,
        y: f64,
    ) -> usize {
        // SAFETY: the caller borrows a contiguous array for this call alone.
        unsafe { borrowed_slice(rects, len) }
            .and_then(|rects| hit_test(rects, x, y))
            .unwrap_or(NO_INDEX)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn hymission_rust_overview_directional_neighbor(
        rects: *const PreviewRect,
        len: usize,
        current: usize,
        direction: i32,
    ) -> usize {
        let direction = match direction {
            0 => Direction::Left,
            1 => Direction::Right,
            2 => Direction::Up,
            3 => Direction::Down,
            _ => return NO_INDEX,
        };
        // SAFETY: the caller borrows a contiguous array for this call alone.
        unsafe { borrowed_slice(rects, len) }
            .and_then(|rects| choose_directional_neighbor(rects, current, direction))
            .unwrap_or(NO_INDEX)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_overview_gesture_commits(
        opening: bool,
        openness: f64,
        speed: f64,
        threshold: f64,
        cancelled: bool,
    ) -> bool {
        overview_gesture_commits(opening, openness, speed, threshold, cancelled)
    }

    fn gesture_side(sign: i32) -> Option<GestureSide> {
        match sign {
            -1 => Some(GestureSide::Negative),
            1 => Some(GestureSide::Positive),
            _ => None,
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_overview_recommand_can_transfer(
        current: i32,
        gesture: i32,
    ) -> bool {
        gesture_side(gesture).is_some_and(|gesture| {
            recommand_visible_gesture_mode(gesture_side(current), gesture)
                == VisibleGestureMode::TransferCapable
        })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_overview_recommand_commit_side(
        progress: f64,
        opening: bool,
        speed: f64,
        threshold: f64,
        cancelled: bool,
    ) -> i32 {
        match recommand_gesture_commit_side(progress, opening, speed, threshold, cancelled) {
            Some(GestureSide::Negative) => -1,
            Some(GestureSide::Positive) => 1,
            None => 0,
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_overview_workspace_swipe_commits(
        gesture_delta: f64,
        gesture_distance: f64,
        cancel_ratio: f64,
        force_speed: f64,
        transition_distance: f64,
        average_visual_speed: f64,
        cancelled: bool,
    ) -> bool {
        workspace_swipe_commits(
            gesture_delta,
            gesture_distance,
            cancel_ratio,
            force_speed,
            transition_distance,
            average_visual_speed,
            cancelled,
        )
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hymission_rust_overview_workspace_change(
        visible: bool,
        applying_commit: bool,
        transition_active: bool,
        closing: bool,
        internal_change: bool,
        allows_switch: bool,
    ) -> i32 {
        match workspace_change_action(WorkspaceChangeContext {
            overview_visible: visible,
            applying_transition_commit: applying_commit,
            transition_active,
            closing,
            internal_focus_or_strip_change: internal_change,
            allows_workspace_switch: allows_switch,
        }) {
            WorkspaceChangeAction::Ignore => 0,
            WorkspaceChangeAction::Rebuild => 1,
            WorkspaceChangeAction::Abort => 2,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_workspace_swipe_finish_matches_native_revert_boundaries() {
        use bridge::hymission_rust_overview_workspace_swipe_commits as commits;
        let release = |delta, force_speed, speed, cancelled| {
            commits(delta, 100.0, 0.5, force_speed, 200.0, speed, cancelled)
        };
        assert!(!release(100.0, 10.0, 100.0, true));
        assert!(!release(1.999, 10.0, 100.0, false));
        assert!(release(-2.0, 10.0, 20.0, false));
        assert!(!release(49.999, 10.0, 19.999, false));
        assert!(release(49.999, 10.0, 20.0, false));
        assert!(release(-50.0, 10.0, 0.0, false));
        assert!(!release(49.999, 0.0, 100.0, false));
        // The native predicate uses `<`, not the inverse of `>=`.
        assert!(release(2.0, 10.0, f64::NAN, false));
        assert!(release(f64::NAN, 10.0, 0.0, false));
    }

    #[test]
    fn bridge_toggle_encodes_scope_and_direction_and_rejects_bad_input() {
        use bridge::hymission_rust_overview_parse_toggle as parse;
        let parse_bytes = |bytes: &[u8]| unsafe { parse(bytes.as_ptr(), bytes.len()) };
        assert_eq!(unsafe { parse(std::ptr::null(), 0) }, 0);
        assert_eq!(unsafe { parse(std::ptr::null(), 1) }, -1);
        assert_eq!(parse_bytes(b"\x0b reverse, onlycurrentworkspace\x0c"), 5);
        assert_eq!(parse_bytes(b"forceall, reverse"), 6);
        for invalid in [b"all".as_slice(), b"forceall, ", b"reverse\0", b"\xff"] {
            assert_eq!(parse_bytes(invalid), -1);
        }
    }

    #[test]
    fn bridge_preview_indices_handle_empty_ranges_and_validate_direction() {
        use bridge::{
            hymission_rust_overview_directional_neighbor as neighbor,
            hymission_rust_overview_hit_test as hit,
        };
        let left = PreviewRect {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        let rects = [left, left, PreviewRect { x: 10.0, ..left }];
        let data = rects.as_ptr();
        let len = rects.len();
        unsafe {
            assert_eq!(hit(std::ptr::null(), 0, 0.0, 0.0), usize::MAX);
            assert_eq!(hit(data, usize::MAX, 0.0, 0.0), usize::MAX);
            assert_eq!(hit(data, len, 10.0, 5.0), 0); // Inclusive edge, stable tie.
            assert_eq!(hit(data, len, f64::NAN, 5.0), usize::MAX);
            assert_eq!(neighbor(data, len, 0, 1), 2);
            assert_eq!(neighbor(data, len, 2, 0), 0);
            assert_eq!(neighbor(data, len, 0, 4), usize::MAX);
            assert_eq!(neighbor(data, len, len, 1), usize::MAX);
        }
    }

    #[test]
    fn bridge_workspace_and_gesture_boundaries_map_to_native_codes() {
        use bridge::{
            hymission_rust_overview_gesture_commits as commits,
            hymission_rust_overview_recommand_can_transfer as transfer,
            hymission_rust_overview_recommand_commit_side as side,
            hymission_rust_overview_workspace_change as change,
        };
        assert_eq!(change(true, true, true, false, true, true), 0);
        assert_eq!(change(true, false, false, false, true, false), 1);
        assert_eq!(change(true, false, false, false, false, false), 2);
        assert!(commits(true, 0.5, 0.0, 0.0, false));
        assert!(!commits(false, 0.5, -30.0, 30.0, false));
        assert!(!commits(false, 0.5, 30.0, 30.0, true));
        assert!(transfer(-1, 1));
        assert!(!transfer(0, 1));
        assert!(!transfer(1, 0));
        assert_eq!(side(0.0001, true, 30.0, 30.0, false), 0);
        assert_eq!(side(-0.49, false, -30.0, 30.0, false), -1);
        assert_eq!(side(0.5, true, 0.0, 30.0, false), 1);
        assert_eq!(side(0.5, false, 30.0, 30.0, false), 0);
    }

    #[test]
    fn ov01_ov02_ov06_scope_and_toggle_grammar() {
        let configured = CollectionPolicy {
            only_active_monitor: true,
            ..CollectionPolicy::default()
        };
        assert_eq!(parse_scope(" \t"), Some(Scope::Default));
        assert_eq!(Scope::Default.collection_policy(configured), configured);
        assert_eq!(parse_scope(" all "), Some(Scope::ForceAll));
        assert_eq!(parse_scope("reverse"), None);
        assert_eq!(
            Scope::OnlyCurrentWorkspace.collection_policy(configured),
            CollectionPolicy {
                only_active_workspace: true,
                only_active_monitor: true,
                include_special: false,
            }
        );
        assert_eq!(
            Scope::ForceAll.collection_policy(configured),
            CollectionPolicy {
                only_active_workspace: false,
                only_active_monitor: false,
                include_special: true,
            }
        );
        for valid in ["reverse, forceall", " forceall , reverse "] {
            assert_eq!(
                parse_toggle_arguments(valid),
                Some(ToggleArguments {
                    scope: Scope::ForceAll,
                    reverse: true,
                })
            );
        }
        for invalid in [
            "all",
            "forceall,",
            "reverse,,forceall",
            "reverse,reverse",
            "forceall,onlycurrentworkspace",
        ] {
            assert_eq!(parse_toggle_arguments(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn ov05_explicit_exit_and_swipe_have_different_focus_priority() {
        let (original, preferred) = (Some(1), Some(2));
        assert_eq!(
            resolve_confirmed_exit_focus(original, preferred, original, true),
            original
        );
        assert_eq!(
            resolve_confirmed_exit_focus(original, preferred, original, false),
            preferred
        );
        assert_eq!(
            resolve_confirmed_exit_focus(None, preferred, original, true),
            preferred
        );
        assert_eq!(
            resolve_gesture_exit_focus(original, preferred, true, true),
            original
        );
        assert_eq!(
            resolve_gesture_exit_focus(original, preferred, false, true),
            preferred
        );
        assert_eq!(
            resolve_gesture_exit_focus(original, preferred, true, false),
            preferred
        );
        assert_eq!(
            resolve_gesture_exit_focus(original, None, true, false),
            original
        );
    }

    #[test]
    fn ws01_switch_route_and_event_precedence() {
        use WorkspaceChangeAction::*;
        use WorkspaceSwitchRoute::*;
        let compact = Scope::OnlyCurrentWorkspace.collection_policy(CollectionPolicy::default());
        let broad = Scope::ForceAll.collection_policy(compact);
        assert_eq!(
            workspace_switch_route(compact, true, false, true),
            Transition
        );
        assert_eq!(workspace_switch_route(compact, true, false, false), Native);
        assert_eq!(workspace_switch_route(broad, true, false, true), Block);
        assert_eq!(workspace_switch_route(broad, false, false, true), Native);
        assert_eq!(workspace_switch_route(broad, true, true, true), Native);
        let external = WorkspaceChangeContext {
            overview_visible: true,
            ..Default::default()
        };
        assert_eq!(workspace_change_action(Default::default()), Ignore);
        assert_eq!(workspace_change_action(external), Abort);
        for rebuild in [
            WorkspaceChangeContext {
                allows_workspace_switch: true,
                ..external
            },
            WorkspaceChangeContext {
                internal_focus_or_strip_change: true,
                ..external
            },
            WorkspaceChangeContext {
                transition_active: true,
                ..external
            },
        ] {
            assert_eq!(workspace_change_action(rebuild), Rebuild);
            assert_eq!(
                workspace_change_action(WorkspaceChangeContext {
                    applying_transition_commit: true,
                    ..rebuild
                }),
                Ignore
            );
            assert_eq!(
                workspace_change_action(WorkspaceChangeContext {
                    closing: true,
                    ..rebuild
                }),
                Ignore
            );
        }
    }

    #[test]
    fn ws02_strip_ids_are_sorted_and_have_one_card_per_numbered_gap() {
        let ids = [9, 2, 2, -4, 10];
        assert_eq!(
            expand_workspace_strip_ids(&ids, StripEmptyMode::Existing),
            vec![-4, 2, 9, 10]
        );
        assert_eq!(
            expand_workspace_strip_ids(&ids, StripEmptyMode::Continuous),
            vec![-4, 2, 3, 9, 10]
        );
        assert_eq!(
            expand_workspace_strip_ids(&[i64::MAX], StripEmptyMode::Continuous),
            vec![i64::MAX]
        );
    }

    #[test]
    fn ws03_workspace_swipe_reverts_on_cancel_or_tiny_motion() {
        let release = |delta, speed, cancelled| {
            workspace_swipe_commits(delta, 100.0, 0.5, 10.0, 200.0, speed, cancelled)
        };
        assert!(!release(100.0, 25.0, true));
        assert!(!release(1.99, 25.0, false));
        assert!(!release(49.0, 19.0, false));
        assert!(release(2.0, 20.0, false));
        assert!(release(-50.0, 0.0, false));
        assert!(!workspace_swipe_commits(
            49.0, 100.0, 0.5, 0.0, 200.0, 50.0, false
        ));
    }

    #[test]
    fn ws05_visibility_gesture_distance_speed_and_cancel() {
        assert!(overview_gesture_commits(true, 0.5, 0.0, 5.0, false));
        assert!(overview_gesture_commits(false, 0.5, 0.0, 5.0, false));
        assert!(!overview_gesture_commits(false, 0.51, 0.0, 5.0, false));
        assert!(overview_gesture_commits(true, 0.1, 5.0, 5.0, false));
        assert!(!overview_gesture_commits(true, 0.9, -5.0, 5.0, false));
        assert!(!overview_gesture_commits(true, 0.9, 5.0, 5.0, true));
        assert!(overview_gesture_commits(false, 0.1, -5.0, 0.0, false));
    }

    #[test]
    fn ws06_recommand_only_transfers_on_opposite_side_and_can_revert() {
        use GestureSide::*;
        use VisibleGestureMode::*;
        assert_eq!(
            recommand_visible_gesture_mode(Some(Positive), Negative),
            TransferCapable
        );
        assert_eq!(
            recommand_visible_gesture_mode(Some(Positive), Positive),
            CloseOnly
        );
        assert_eq!(recommand_visible_gesture_mode(None, Negative), CloseOnly);
        assert_eq!(
            recommand_gesture_commit_side(-0.5, true, 0.0, 5.0, false),
            Some(Negative)
        );
        assert_eq!(
            recommand_gesture_commit_side(0.2, false, -5.0, 5.0, false),
            Some(Positive)
        );
        assert_eq!(
            recommand_gesture_commit_side(0.9, false, 5.0, 5.0, false),
            None
        );
        assert_eq!(
            recommand_gesture_commit_side(0.0001, true, 5.0, 5.0, false),
            None
        );
        assert_eq!(
            recommand_gesture_commit_side(-0.9, true, 5.0, 5.0, true),
            None
        );
    }

    fn preview(x: f64, y: f64) -> PreviewRect {
        PreviewRect {
            x,
            y,
            width: 10.0,
            height: 10.0,
        }
    }

    #[test]
    fn ov04_hit_test_uses_displayed_bounds_and_stable_overlap_order() {
        let rects = [preview(0.0, 0.0), preview(4.0, 0.0)];
        assert_eq!(hit_test(&rects, 7.0, 5.0), Some(0));
        assert_eq!(hit_test(&rects, 10.0, 5.0), Some(1));
        assert_eq!(hit_test(&rects, 14.0, 10.0), Some(1));
        assert_eq!(hit_test(&rects, 15.0, 5.0), None);
    }

    #[test]
    fn ov04_directional_navigation_scores_global_geometry() {
        let rects = [
            preview(0.0, 0.0),
            preview(20.0, 20.0),
            preview(30.0, 0.0),
            preview(30.0, 0.0),
        ];
        assert_eq!(
            choose_directional_neighbor(&rects, 0, Direction::Right),
            Some(2)
        );
        assert_eq!(
            choose_directional_neighbor(&rects, 0, Direction::Down),
            Some(1)
        );
        assert_eq!(choose_directional_neighbor(&rects, 0, Direction::Up), None);
        assert_eq!(
            choose_directional_neighbor(&rects, 0, Direction::Left),
            None
        );
        assert_eq!(
            choose_directional_neighbor(&rects, 4, Direction::Right),
            None
        );
    }

    #[test]
    fn ov04_ov06_cycle_wraps_in_both_directions() {
        assert_eq!(choose_cyclic_index(4, 3, 1), Some(0));
        assert_eq!(choose_cyclic_index(4, 0, -1), Some(3));
        assert_eq!(choose_cyclic_index(4, 0, 4), None);
        assert_eq!(choose_cyclic_index(4, 4, 1), None);
        assert_eq!(choose_cyclic_index(1, 0, 1), None);
    }
}
