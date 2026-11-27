//! Identity: accounts, passwords, sessions, single-use tokens and the
//! authentication email outbox (Phase 2, ADR-002, ADR-006).
//!
//! Security rules this crate enforces:
//! - passwords are hashed with Argon2id and checked against a leaked-password list;
//! - session, CSRF and email tokens are random, and only their SHA-256 hashes are stored;
//! - responses for sign-up, sign-in and reset never reveal whether an account exists.

pub mod accounts;
pub mod email;
pub mod error;
pub mod password;
pub mod retention;
pub mod security;
pub mod session;
pub mod token;

pub use error::IdentityError;
