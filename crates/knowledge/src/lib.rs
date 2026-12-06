//! Knowledge documents (roadmap step 6).
//!
//! Organizations upload documents to a workspace; agents answer from them
//! and name their sources. This crate does the pure work: reading the text
//! out of a file ([`extract`]) and cutting it into passages that are found
//! and quoted on their own ([`chunk`]). Storing and searching live in the
//! `tenancy` crate.

pub mod chunk;
pub mod extract;

pub use chunk::chunks;
pub use extract::{ExtractError, FileType, extract};
