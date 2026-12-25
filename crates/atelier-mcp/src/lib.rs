//! atelier-mcp: the MCP server that exposes [`atelier_studio::Studio`] as tools.
//!
//! Two transports share one tool router: stdio ([`server::run`]) for clients
//! that spawn the binary, and streamable HTTP ([`server::run_http`]) mounted at
//! `/mcp`.

#![forbid(unsafe_code)]
#![allow(clippy::too_many_arguments)]

pub mod server;
pub mod skills;

/// Whether this build accepts `repeat.motion` in editing passes. Cargo can
/// enable it through any dependent crate, including for a shared workspace.
pub const MOTION_ENABLED: bool = cfg!(feature = "motion");
