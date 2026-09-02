//! `adapterctl` — installer/CLI for agent-connector.
//!
//! The `main.rs` binary is the CLI entry point. This `lib.rs` exists so that
//! integration tests (tests/) can import the modules (`managed_docker`,
//! `install_flow`, ...) without running the CLI.

pub mod cancel;
pub mod config_template;
pub mod install_flow;
pub mod managed_docker;
pub mod platform;
pub mod postgres_lifecycle;
