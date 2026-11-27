//! Readiness checks for external dependencies.

use async_trait::async_trait;

/// Why a dependency check failed. The message is for operators and logs; it
/// must never contain credentials or connection strings.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct CheckError(pub String);

/// A dependency the API needs before it can serve traffic.
#[async_trait]
pub trait DependencyCheck: Send + Sync {
    /// Short, stable name shown in the readiness response (for example `postgres`).
    fn name(&self) -> &'static str;

    /// Confirms the dependency is reachable.
    async fn check(&self) -> Result<(), CheckError>;
}
