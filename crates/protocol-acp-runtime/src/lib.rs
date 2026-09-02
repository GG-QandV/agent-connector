//! `protocol-acp-runtime` — ACP stdio JSON-RPC 2.0 runtime.
//!
//! ACP (agentclientprotocol.com, protocol v1) — JSON-RPC 2.0 over stdio,
//! newline-delimited, no embedded newline in a single line; stdout is reserved
//! for protocol messages only.
//!
//! There is no confirmed ready-made ACP Rust SDK in the workspace (a2a-rs is
//! A2A, a different protocol). We implement a typed JSON-RPC 2.0 loop ourselves
//! per the official ACP specification, using `protocol-acp-mapper` to
//! translate into `AdapterCore` commands. Errors: parse error / invalid request
//! (JSON-RPC envelope); method-specific ones — through the mapper.
//!
//! Properties (Block 2):
//! - line-by-line read loop; each line is one JSON-RPC message;
//! - malformed JSON → parse error as a protocol message, the loop continues;
//! - invalid envelope → invalid-request error (with the same id, if extracted);
//! - notification (no id) → never write to stdout;
//! - max line size from config; exceeding it → explicit error before mapper/core;
//! - stdout — valid JSON-RPC lines + newline only, flush after writing;
//! - all logs/diagnostics — to stderr via tracing;
//! - draining on a cancel-token; EOF → clean exit without panic.

pub mod codec;
pub mod runtime;

pub use codec::{JsonRpcError, JsonRpcId, JsonRpcRequest, JsonRpcResponse};
pub use runtime::{AcpRuntime, AcpRuntimeConfig, StdinOut};
