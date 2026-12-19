//! Private C ABI for the C++ adapter; no native compositor objects cross it.

use std::{collections::BTreeSet, slice, str};

#[unsafe(no_mangle)]
pub extern "C" fn hymission_rust_cyclic_index(count: usize, current: usize, step: i32) -> usize {
    // `usize::MAX` cannot be a valid index (even when count is `usize::MAX`).
    crate::overview::choose_cyclic_index(count, current, step).unwrap_or(usize::MAX)
}

#[unsafe(no_mangle)]
pub extern "C" fn hymission_rust_stage_transition_progress(elapsed: f64, duration: f64) -> f64 {
    crate::stage::transition_progress(elapsed, duration)
}

#[repr(C)]
pub struct WorkspaceResult {
    value: i64,
    found: bool,
}

impl From<Option<i64>> for WorkspaceResult {
    fn from(value: Option<i64>) -> Self {
        Self {
            value: value.unwrap_or_default(),
            found: value.is_some(),
        }
    }
}

// Native std::vector::data() may be null for an empty range.
unsafe fn input_slice<'a, T>(ptr: *const T, len: usize) -> Option<&'a [T]> {
    if len == 0 {
        return Some(&[]);
    }
    if ptr.is_null() || len > isize::MAX as usize / size_of::<T>() {
        return None;
    }
    // SAFETY: the caller guarantees readable, aligned, immutable storage
    // for the duration of this call. The length bound is checked above.
    Some(unsafe { slice::from_raw_parts(ptr, len) })
}

/// # Safety
/// Nonempty pointer/length pairs must designate aligned, initialized contiguous
/// storage which is not changed for this call. Empty ranges may be null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hymission_rust_relative_target(
    selector: *const u8,
    selector_len: usize,
    current: i64,
    ordered: *const i64,
    ordered_len: usize,
    unavailable: *const i64,
    unavailable_len: usize,
) -> WorkspaceResult {
    let target = || {
        // SAFETY: all three pairs are borrowed for this call only, as specified above.
        let selector = str::from_utf8(unsafe { input_slice(selector, selector_len) }?).ok()?;
        let ordered = unsafe { input_slice(ordered, ordered_len) }?;
        let unavailable = unsafe { input_slice(unavailable, unavailable_len) }?;
        let unavailable: BTreeSet<_> = unavailable.iter().copied().collect();
        crate::tiles::relative_target(selector, current, ordered, &unavailable)
    };
    target().into()
}
