//! Infrastructure adapters: PostgreSQL, Redis, S3-compatible object storage,
//! SMTP mail and telemetry.
//!
//! Application code depends on the traits here (`ObjectStore`, `MailSender`,
//! `DependencyCheck`), never on a specific vendor SDK.

pub mod cache;
pub mod crypto;
pub mod db;
pub mod health;
pub mod mail;
pub mod ratelimit;
pub mod storage;
pub mod telemetry;

pub use health::{CheckError, DependencyCheck};
