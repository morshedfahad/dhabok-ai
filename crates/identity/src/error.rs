//! Identity errors. Variants map to API error codes; none of them carries
//! information that would reveal whether an account exists.

/// A rule a submitted value broke, reported to the user by field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldError {
    pub field: &'static str,
    pub code: &'static str,
}

#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    /// One or more fields are invalid.
    #[error("validation failed")]
    Validation(Vec<FieldError>),
    /// Wrong email or password, or the account can't sign in. Deliberately vague.
    #[error("invalid credentials")]
    InvalidCredentials,
    /// The password was right but the email address isn't verified yet.
    #[error("email not verified")]
    EmailNotVerified,
    /// A verification or reset token is unknown, used or expired.
    #[error("invalid or expired token")]
    InvalidToken,
    /// No valid session.
    #[error("not authenticated")]
    Unauthenticated,
    /// A two-step verification code is wrong, reused or expired.
    #[error("invalid two-step verification code")]
    InvalidMfaCode,
    /// Two-step verification is already set up.
    #[error("two-step verification already enrolled")]
    MfaAlreadyEnrolled,
    /// Two-step verification is not set up (or enrollment wasn't started).
    #[error("two-step verification not enrolled")]
    MfaNotEnrolled,
    /// Sign-up is invitation-only and no valid invitation was given.
    #[error("sign-up is by invitation only")]
    SignUpClosed,
    /// That way of signing in is switched off.
    #[error("sign-in method is switched off")]
    MethodDisabled,
    #[error("database error")]
    Database(#[from] sqlx::Error),
    #[error("password hashing failed")]
    Hashing,
}

impl IdentityError {
    #[must_use]
    pub fn field(field: &'static str, code: &'static str) -> Self {
        Self::Validation(vec![FieldError { field, code }])
    }
}
