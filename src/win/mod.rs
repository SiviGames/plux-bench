//! Everything that talks to Windows.
//!
//! Only counters are read. No other process is opened, injected into or
//! hooked, and nothing is written outside the report folder.

#[cfg(not(target_pointer_width = "64"))]
compile_error!("plux-bench supports 64-bit Windows only");

pub mod collector;
pub mod console;
mod gui;
mod hotkeys;
mod net_trace;
mod perf_counters;
mod processes;
mod prompt;
pub mod sysinfo;
pub mod util;
