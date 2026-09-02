//! crates/adapterctl/src/cancel.rs — graceful cancel helper (parts 1+3 of
//! adapterctl_graceful_cancel.rs): `run_cancellable()` wraps a future in
//! select! with ctrl_c(). Part 2 (docker pull) is built into managed_docker.rs;
//! atomic backup — into postgres_lifecycle.rs.

#[derive(Debug, thiserror::Error)]
pub enum CancelError {
    #[error("operation '{0}' was interrupted (Ctrl+C)")]
    Interrupted(String),
}

/// Wraps a future in select! with ctrl_c(), returns Err(Interrupted)
/// instead of an instant process abort — the calling code gets a chance
/// to do cleanup (remove .tmp, print status).
pub async fn run_cancellable<F, T>(operation_name: &str, future: F) -> Result<T, CancelError>
where
    F: std::future::Future<Output = T>,
{
    tokio::select! {
        result = future => Ok(result),
        _ = tokio::signal::ctrl_c() => {
            Err(CancelError::Interrupted(operation_name.to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn completes_when_not_interrupted() {
        let result = run_cancellable("test", async { 42 }).await;
        assert_eq!(result.unwrap(), 42);
    }
}
