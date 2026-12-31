//! `heat-mcp`: an MCP server over stdio for heat-online.ru (HEAT = Hyper
//! Elo and Tournaments). Three tools — `list_events`, `get_event`,
//! `export_rosters` — are thin projections over the `heat-core` client;
//! the core's politeness invariants hold here too (see `server.rs`).
//! Nothing in this crate prints to stdout: stdout is the protocol.

pub mod dto;
pub mod error;
pub mod server;
