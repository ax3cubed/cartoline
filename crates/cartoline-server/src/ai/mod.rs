//! The model side of Ask (phase 6): the provider registry and the `ModelClient` trait the loop
//! sees (AI-07), the outbound request policy every model call passes (AI-09) and the key store
//! and redactor (AI-08). Nothing here is reachable from the MCP command path, and nothing here
//! opens a socket by itself: a client asks the policy for a validated, pinned address first. The real
//! clients are `provider` (HTTP APIs) and `cli` (the user's installed `claude` or `codex`).
//!
//! ponytail: this stays a module of the server crate, not a crate of its own; the MCP server is
//! in the same crate, so "not linked into mcp" holds by module graph, not by the linker.

pub mod cli;
pub mod client;
pub mod keys;
pub mod policy;
pub mod provider;
pub mod registry;
pub mod routes;
