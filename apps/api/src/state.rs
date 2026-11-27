//! Shared application state.

use std::sync::Arc;
use std::time::Duration;

use infrastructure::DependencyCheck;

/// State available to every handler.
#[derive(Clone)]
pub struct AppState {
    /// Dependencies checked by `/api/v1/ready`.
    pub checks: Arc<Vec<Arc<dyn DependencyCheck>>>,
    /// The longest a single readiness check may take.
    pub check_timeout: Duration,
}

impl AppState {
    #[must_use]
    pub fn new(checks: Vec<Arc<dyn DependencyCheck>>, check_timeout: Duration) -> Self {
        Self {
            checks: Arc::new(checks),
            check_timeout,
        }
    }
}
