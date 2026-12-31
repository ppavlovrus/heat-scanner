//! Binary surface: CLI parsing and dispatch. Everything else lives in the
//! library so integration tests can reach it.

use anyhow::Result;
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

use heat_cli::commands;
use heat_core::config;

#[derive(Debug, Parser)]
#[command(
    name = "heat-scanner",
    version,
    about = "Polite scanner for heat-online.ru (HEAT tournaments)"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// List upcoming events in a city (public, no credentials needed)
    Upcoming {
        /// City name as in the HEAT dictionary (e.g. "Москва")
        #[arg(long, default_value = "Москва")]
        city: String,
        /// How many days ahead to look
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u32).range(1..=366))]
        days: u32,
        /// Game system: dictionary name or alias (wh40k, 40k, aos)
        #[arg(long, default_value = "wh40k")]
        system: String,
    },
    /// Harvest finished tournaments from the last N days (registrations + rosters)
    Scan {
        /// Restrict to one city (omit for all cities)
        #[arg(long)]
        city: Option<String>,
        /// How many days back to look
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u32).range(1..=366))]
        days: u32,
        /// Restrict to one game system (omit for all systems)
        #[arg(long)]
        system: Option<String>,
    },
    /// Fetch and store one event: record, registrations, roster export
    Event {
        /// HEAT event id (the number in the site's event URL)
        event_id: u64,
    },
}

fn main() -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    // Logs go to stderr so warnings never interleave the result tables.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(filter)
        .init();

    let cli = Cli::parse();
    let cfg = config::Config::load()?;

    match cli.command {
        Command::Upcoming { city, days, system } => commands::upcoming(&cfg, &city, days, &system),
        Command::Scan { city, days, system } => {
            commands::scan(&cfg, city.as_deref(), days, system.as_deref())
        }
        Command::Event { event_id } => commands::event(&cfg, event_id),
    }
}
