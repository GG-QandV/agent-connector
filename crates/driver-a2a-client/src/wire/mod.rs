//! crates/driver-a2a-client/src/wire/mod.rs
//!
//! Wire format — a transport detail. AgentDriver logic (invoke/cancel/
//! provide_input) works only with NormalizedTask and never sees
//! JSON-RPC method names or field casing of a particular dialect.

pub mod sdk;
pub mod spec;

use crate::error::A2aClientError;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalizedState {
    Submitted,
    Working,
    InputRequired,
    AuthRequired,
    Completed,
    Failed,
    Canceled,
    Rejected,
}

#[derive(Clone, Debug, Default)]
pub struct NormalizedPart {
    pub text: Option<String>,
    pub raw: Option<Vec<u8>>,
    pub uri: Option<String>,
    pub mime_type: Option<String>,
}

impl NormalizedPart {
    pub fn text(s: impl Into<String>) -> Self {
        Self {
            text: Some(s.into()),
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug)]
pub struct NormalizedTask {
    pub id: String,
    pub context_id: Option<String>,
    pub state: NormalizedState,
    pub status_message: Option<String>,
    pub output_parts: Vec<NormalizedPart>,
}

/// Which RPC method to use for a given operation. Explicit, not via a
/// unified enum — each wire decides on its own how the method is named and where
/// to put task_id (taskId camelCase vs id in the params of the flat tasks/get).
pub enum A2aOperation<'a> {
    SendMessage {
        parts: &'a [NormalizedPart],
        context_id: Option<&'a str>,
        task_id: Option<&'a str>,
    },
    GetTask {
        task_id: &'a str,
    },
    CancelTask {
        task_id: &'a str,
    },
}

pub trait A2aWire: Send + Sync {
    /// Human-readable wire-format name — used only in error
    /// messages (see error::from_jsonrpc_error), does not affect the protocol.
    fn name(&self) -> &'static str;

    /// JSON-RPC method for this operation in this wire format.
    fn jsonrpc_method(&self, op: &A2aOperation<'_>) -> &'static str;

    /// Builds the JSON-RPC request `params` for this operation.
    fn build_params(&self, op: &A2aOperation<'_>) -> Value;

    /// Parses the response `result` into a normalized Task, regardless of
    /// whether it was the SendMessage, GetTask or CancelTask operation —
    /// all three return a Task-like structure in both wire formats.
    fn parse_task(&self, result: &Value) -> Result<NormalizedTask, A2aClientError>;
}
