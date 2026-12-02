//! Admin errors. Variants map to API error codes.

#[derive(Debug, thiserror::Error)]
pub enum AdminError {
    /// The caller lacks the platform permission.
    #[error("forbidden")]
    Forbidden,
    #[error("not found")]
    NotFound,
    /// The request is understood but not allowed in the current state.
    #[error("conflict: {0}")]
    Conflict(&'static str),
    /// A field is invalid.
    #[error("invalid field {field}: {code}")]
    Validation {
        field: &'static str,
        code: &'static str,
    },
    #[error("database error")]
    Database(#[from] sqlx::Error),
}
