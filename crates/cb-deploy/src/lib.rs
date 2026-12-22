//! Installing and removing CutBeam for the current Windows user.
#![cfg(windows)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod setup;
pub mod window;

pub use setup::{Plan, SetupError, System, install, uninstall, update};
