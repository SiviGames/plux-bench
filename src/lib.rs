//! plux-bench: records the counters Task Manager shows for chosen programs
//! and writes a self-contained HTML report plus a CSV with the raw samples.
//!
//! Everything except [`win`] is platform-neutral and unit-tested on any OS.

pub mod accounting;
pub mod cli;
pub mod csv;
pub mod gpu;
pub mod json;
pub mod lang;
pub mod matcher;
pub mod model;
pub mod recorder;
pub mod report;
pub mod spi;
pub mod stats;

#[cfg(windows)]
pub mod win;
