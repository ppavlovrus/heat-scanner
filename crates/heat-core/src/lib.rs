//! heat-core — the client core for heat-online.ru (HEAT: Hyper Elo and
//! Tournaments): wire models, a polite API client, configuration and the
//! local data store. Front-ends (the `heat-scanner` CLI, the `heat-mcp`
//! server) are thin layers over this crate.
//!
//! Module layout: [`config`] loads settings and credentials from the
//! environment, [`models`] holds the wire types, [`api`] owns every HTTP
//! call (sequential and throttled) plus the dictionary lookups, [`dates`]
//! formats timestamps for display and for wire filters, [`store`] writes
//! the `data/` output.

pub mod api;
pub mod config;
pub mod dates;
pub mod models;
pub mod store;

/// Offline test doubles (a mock HEAT server, the captured fixtures) —
/// only with the `test-support` feature.
#[cfg(feature = "test-support")]
pub mod testing;
