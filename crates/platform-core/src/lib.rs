//! Platform core: domain-level types shared by every Dhabok AI component.
//!
//! This crate performs no I/O. It holds identifiers, the standard API error
//! envelope and other types that must stay identical across the API, workers
//! and tests.

pub mod error;
pub mod ids;

pub use error::{ErrorBody, ErrorCode, ErrorEnvelope};
pub use ids::RequestId;
