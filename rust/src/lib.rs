//! Compositor-independent policies for Hymission. Native window and output
//! objects remain owned by the C++ adapter.
#![deny(unsafe_op_in_unsafe_fn)]

mod ffi;
pub mod overview;
pub mod stage;
pub mod tiles;
