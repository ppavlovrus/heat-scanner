//! heat-scanner — a polite CLI scanner for heat-online.ru (HEAT: Hyper
//! Elo and Tournaments).
//!
//! Module layout: [`config`] loads settings and credentials from the
//! environment, [`models`] holds the wire types, [`api`] owns every HTTP
//! call (sequential and throttled), [`store`] writes the `data/` output,
//! [`commands`] implements the subcommands.

pub mod api;
pub mod commands;
pub mod config;
pub mod models;
pub mod store;
