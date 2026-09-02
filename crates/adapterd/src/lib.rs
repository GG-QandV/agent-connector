//! `adapterd` — composition root and daemon lifecycle.
//!
//! This `lib.rs` re-exports `config` publicly so that `adapterctl`
//! (installer/CLI) can use the same config types as the daemon
//! itself, without duplicating the parser. The `main.rs` binary in this same
//! crate uses `mod config;` directly.

pub mod config;
