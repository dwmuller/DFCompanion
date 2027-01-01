//! Native window support for DFCompanion using Wry and WinIT.
//!
//! All types and functions in this crate are Windows-only. On other platforms
//! the crate compiles to an empty stub.

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::{run_window, show_native_error, Placement, WindowConfig, WindowError};
