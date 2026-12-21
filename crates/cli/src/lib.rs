//! Shared Tele-Drive service library used by the CLI binary and desktop shell.
//!
//! The desktop application calls the same transfer, recovery, session and
//! mount implementations as the command-line entry points so both surfaces
//! share one set of locks, receipts and integrity checks.

pub mod activity_log;
pub mod audit;
pub mod cache;
pub mod crypto;
pub mod desktop;
pub mod diagnostics;
pub mod encryption;
pub mod i18n;
pub mod migration;
#[cfg(all(windows, target_arch = "x86_64", feature = "mount"))]
pub mod mount;
pub mod network;
pub mod recovery;
pub mod release;
pub mod sync;
pub mod tdlib;
pub mod telegram;
