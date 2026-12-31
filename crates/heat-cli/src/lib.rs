//! `heat-scanner`, the command line over `heat-core` (the HEAT client:
//! heat-online.ru). [`commands`] implements the subcommands — resolve
//! dictionaries, call the API, store, print; `main.rs` parses and
//! dispatches.

#![expect(clippy::print_stdout, reason = "a console tool reports through stdout")]

pub mod commands;
