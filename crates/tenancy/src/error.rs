//! Tenancy errors.

use identity::error::FieldError;

#[derive(Debug, thiserror::Error)]
pub enum TenancyError {
    /// Missing, or outside the caller's reach. Deliberately the same answer.
    #[error("not found")]
    NotFound,
    /// The caller can see the resource but may not do this.
    #[error("forbidden")]
    Forbidden,
    #[error("validation failed")]
    Validation(Vec<FieldError>),
    #[error("conflict")]
    Conflict(&'static str),
    /// The invitation is unknown, used, revoked, expired or for another email.
    #[error("invalid invitation")]
    InvalidInvitation,
    /// The organization doesn't have this module (or it is switched off).
    #[error("module not enabled")]
    ModuleNotEnabled(&'static str),
    /// The organization has no credits left for AI use.
    #[error("insufficient credits")]
    InsufficientCredits,
    #[error("database error")]
    Database(#[from] sqlx::Error),
}

impl TenancyError {
    #[must_use]
    pub fn field(field: &'static str, code: &'static str) -> Self {
        Self::Validation(vec![FieldError { field, code }])
    }
}
