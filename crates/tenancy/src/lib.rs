//! Tenancy: tenants, workspaces, memberships, roles, teams, invitations and
//! the tenant audit log (Phase 2, ADR-001).
//!
//! Isolation rules (threats TEN-1 to TEN-4):
//! - every query runs in a transaction scoped with [`context::scoped`], which
//!   sets the row-level-security context, and also filters by tenant itself;
//! - access is computed on the server from role bindings ([`access::Access`]);
//! - a resource outside the caller's reach is reported as `NotFound`, so its
//!   existence never leaks; `Forbidden` is used only when the caller can
//!   already see the resource.

pub mod access;
pub mod agents;
pub mod artifacts;
pub mod audit;
pub mod catalog;
pub mod chat;
pub mod connections;
pub mod context;
pub mod credits;
pub mod customer_chat;
pub mod departments;
pub mod dropship;
pub mod error;
pub mod invitations;
pub mod knowledge;
pub mod kotha;
pub mod markets;
pub mod members;
pub mod memory;
pub mod modules;
pub mod monitoring;
pub mod notifications;
pub mod objective_schedules;
pub mod objectives;
pub mod payments;
pub mod shop;
pub mod slug;
pub mod social;
pub mod tasks;
pub mod team;
pub mod teams;
pub mod tenants;
pub mod tool_use;
pub mod voice;
pub mod workflow_schedules;
pub mod workflows;
pub mod workspaces;

pub use access::{Access, Permission};
pub use context::RequestMeta;
pub use error::TenancyError;
