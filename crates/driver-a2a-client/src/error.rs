//! crates/driver-a2a-client/src/error.rs
//!
//! Unified error type for driver-a2a-client. Covers transport, JSON-RPC protocol
//! and A2A-domain-specific situations (context lost, method mismatch).

// ============================================================================
// FIX (from the ACP-A2A_gateway error-handling audit)
//
// Fixes a defect found from the evidence in the gateway code (transport_http.rs):
//
// - dispatch_a2a_method on an UNKNOWN METHOD (no such match arm) →
//   anyhow::bail!("method_not_found: {other}") → in rpc_handler this is a plain
//   Err(e), not ContextLost → generic arm → status=200, code=-32000
//   (transport_http.rs:236, comment "The -32000..-32099 range is reserved
//   by JSON-RPC for application errors").
// - the gateway returns -32601 ONLY from AdapterError::rpc_code() for the
//   UnknownAgent variant — i.e. when the agent_id itself is not found in the registry
//   (transport_http.rs:105), not when a method is unrecognized.
//
// The previous from_jsonrpc_error implementation matched only code == -32601 as
// the sign of a "wrong wire_format" — i.e. an SDK client with a typo in the method
// (e.g. lowercase "sendMessage", which appears in no arm of
// dispatch_a2a_method) gets -32000 with text "method_not_found: sendMessage"
// and falls through into the generic RemoteError without a wire_format hint, although
// the cause of the error is exactly the same — a mismatch of the method name with the expected
// server dialect.
//
// Fix: the wire_format hint must trigger on TWO
// independent conditions:
//   1. code == -32601 (agent not found — still worth mentioning wire_format
//      in the diagnostics just in case, but this is not a rock-solid
//      sign of a wrong format; keep as before, a separate
//      error variant, do NOT rename to MethodNotFound).
//   2. code == -32000 AND message contains the substring "method_not_found:" —
//      this is the real sign of "method not recognized by the dispatcher",
//      which points to a wire_format mismatch far more often than to
//      a genuine typo in the agent name.
//
// Both cases collapse into a single MethodNotFound error variant so client-side
// code (e.g. driver-a2a-client::lib.rs) can react uniformly to
// a "wrong format", regardless of which concrete code the server
// returned in a particular version/build.
// ============================================================================

use std::fmt;

#[derive(Debug)]
pub enum A2aClientError {
    /// Transport error (network, timeout, invalid HTTP response).
    Http(String),

    /// Response body does not match the expected JSON-RPC structure
    /// (no `result`, no `task`, required fields missing).
    ProtocolError(String),

    /// Server could not match the requested method to its dialect.
    /// Triggers on two different gateway codes (see from_jsonrpc_error):
    /// -32601 (agent not found — not about format on its own, but included
    /// in this category out of caution) and -32000 with text
    /// "method_not_found:" (the real sign of a method mismatch).
    MethodNotFound {
        method: String,
        wire_format: &'static str,
        /// The exact code sent by the server — important for diagnostics: -32601
        /// and -32000/method_not_found differ in the likely cause,
        /// and the error text must honestly name the source.
        server_code: i64,
        server_message: String,
    },

    /// Server returned `-32010` (context lost, e.g. after the agent behind
    /// the gateway restarted). Retryable: the client must start a new context_id.
    ContextLost { server_message: String },

    /// Any other application-level error (`-32000` and the remaining codes).
    RemoteError { code: i64, message: String },
}

impl fmt::Display for A2aClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            A2aClientError::Http(msg) => write!(f, "A2A transport error: {msg}"),
            A2aClientError::ProtocolError(msg) => write!(f, "A2A protocol error: {msg}"),
            A2aClientError::MethodNotFound {
                method,
                wire_format,
                server_code,
                server_message,
            } => write!(
                f,
                "Method '{method}' not recognized by server (wire_format={wire_format}, \
                 server_code={server_code}). Hint: check that the endpoint's wire_format \
                 matches the server's expected JSON-RPC dialect (sdk ↔ SendMessage/GetTask/ \
                 CancelTask, spec ↔ message/send/tasks/get/tasks/cancel). Note: servers may \
                 report this as -32601 (unknown agent path) or as a generic application error \
                 (e.g. -32000) with 'method_not_found:' in the message — both are treated as \
                 the same class of error here. Server said: {server_message}"
            ),
            A2aClientError::ContextLost { server_message } => write!(
                f,
                "A2A context lost (-32010), likely due to agent restart behind the \
                 gateway. Retry with a fresh context_id (do not reuse task_id). \
                 Server said: {server_message}"
            ),
            A2aClientError::RemoteError { code, message } => {
                write!(f, "A2A remote error [{code}]: {message}")
            }
        }
    }
}

impl std::error::Error for A2aClientError {}

/// Substring used to recognize "method not found by the dispatcher" inside
/// a generic application error (-32000 and similar). Taken verbatim from
/// the format produced by dispatch_a2a_method on the gateway:
/// `anyhow::bail!("method_not_found: {other}")`.
const METHOD_NOT_FOUND_MARKER: &str = "method_not_found:";

/// Builds an error from the JSON-RPC `error` object body, given the method and wire_format
/// of the current request — so that MethodNotFound carries a hint right away.
pub fn from_jsonrpc_error(
    code: i64,
    message: &str,
    method: &str,
    wire_format: &'static str,
) -> A2aClientError {
    let looks_like_unknown_method = code == -32601 || message.contains(METHOD_NOT_FOUND_MARKER);

    if looks_like_unknown_method {
        return A2aClientError::MethodNotFound {
            method: method.to_string(),
            wire_format,
            server_code: code,
            server_message: message.to_string(),
        };
    }

    match code {
        -32010 => A2aClientError::ContextLost {
            server_message: message.to_string(),
        },
        other => A2aClientError::RemoteError {
            code: other,
            message: message.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_32601_is_still_method_not_found() {
        let err = from_jsonrpc_error(-32601, "unknown agent_id: hermes", "SendMessage", "sdk");
        assert!(matches!(
            err,
            A2aClientError::MethodNotFound {
                server_code: -32601,
                ..
            }
        ));
    }

    /// Regression found from the real gateway code: an unknown
    /// method on the shared dispatcher yields -32000, NOT -32601. The previous version
    /// of from_jsonrpc_error let this case slip into a generic RemoteError,
    /// losing the wire_format hint exactly where it is needed most —
    /// a typo in the method name (e.g. foreign casing) looks exactly
    /// like this on the server side.
    #[test]
    fn code_32000_with_method_not_found_text_is_recognized() {
        let err = from_jsonrpc_error(
            -32000,
            "method_not_found: sendMessage",
            "sendMessage",
            "sdk",
        );
        match err {
            A2aClientError::MethodNotFound {
                server_code,
                server_message,
                ..
            } => {
                assert_eq!(server_code, -32000);
                assert!(server_message.contains("method_not_found"));
            }
            other => panic!("expected MethodNotFound, got {other:?}"),
        }
    }

    /// Control test: -32000 WITHOUT the method_not_found marker is an ordinary
    /// application error (e.g. an agent refusal); it must not be masked
    /// as MethodNotFound by code alone. The distinction is made by TEXT, not by
    /// code, because the gateway uses -32000 for a wide class of errors,
    /// not only for method mismatch.
    #[test]
    fn code_32000_without_marker_stays_generic_remote_error() {
        let err = from_jsonrpc_error(
            -32000,
            "agent process crashed unexpectedly",
            "SendMessage",
            "sdk",
        );
        assert!(matches!(
            err,
            A2aClientError::RemoteError { code: -32000, .. }
        ));
    }

    #[test]
    fn code_32010_is_still_context_lost_and_not_shadowed_by_method_check() {
        let err = from_jsonrpc_error(-32010, "context expired", "SendMessage", "sdk");
        assert!(matches!(err, A2aClientError::ContextLost { .. }));
    }

    #[test]
    fn display_message_mentions_both_possible_codes() {
        let err = from_jsonrpc_error(
            -32000,
            "method_not_found: SendMessage",
            "SendMessage",
            "spec",
        );
        let text = err.to_string();
        assert!(text.contains("wire_format=spec"));
        assert!(text.contains("-32601"));
        assert!(text.contains("-32000"));
    }
}
