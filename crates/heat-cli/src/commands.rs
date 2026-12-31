//! Subcommand implementations: resolve dictionaries, call the API, store
//! results, print human-readable output. Printing lives here — this is
//! the CLI edge.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use time::{Duration, OffsetDateTime};

use heat_core::api::{EventFilter, HeatClient};
use heat_core::config::Config;
use heat_core::dates::{display_date, rfc3339};
use heat_core::models::{Event, Registration, status_names};
use heat_core::store::Store;

/// What HEAT sees in `User-Agent`: the published tool name and version.
const USER_AGENT: &str = concat!("heat-scanner/", env!("CARGO_PKG_VERSION"));

/// Statuses whose tournaments carry final data worth harvesting.
const HARVEST_STATUS_CODES: &[&str] = &["finished", "results_published"];

/// A client for one run. No credentials are stored inside it: the CLI
/// logs in explicitly and exactly once (`login`), so a rejected token
/// ends the run instead of starting a new session.
fn client(cfg: &Config) -> Result<HeatClient> {
    Ok(HeatClient::new(&cfg.base_url, USER_AGENT, None)?)
}

/// A dictionary hit, or an error that names what was looked up.
fn found<T>(item: Option<T>, what: &str, name: &str) -> Result<T> {
    item.with_context(|| format!("{what} {name:?} is not in the HEAT dictionary"))
}

/// Optional slot count for display: absent or the site's negative
/// "not tracked" sentinel both render as "-".
fn opt(value: Option<i64>) -> String {
    value
        .filter(|v| *v >= 0)
        .map_or_else(|| "-".to_owned(), |v| v.to_string())
}

/// Login with the configured credentials; authed commands call this once
/// at their start.
fn login(cfg: &Config, client: &mut HeatClient, for_what: &str) -> Result<()> {
    let email = cfg.email.clone().with_context(|| {
        format!("{for_what} needs credentials: set HEAT_EMAIL (see .env.example)")
    })?;
    let password = cfg.password.clone().with_context(|| {
        format!("{for_what} needs credentials: set HEAT_PASSWORD (see .env.example)")
    })?;
    client.login(&email, &password).context("login to HEAT")
}

/// `upcoming`: a public window query, printed as a table.
///
/// # Errors
///
/// When the city or system is not in the HEAT dictionaries or any HEAT
/// request fails.
pub fn upcoming(cfg: &Config, city: &str, days: u32, system: &str) -> Result<()> {
    let mut client = client(cfg)?;
    let city = found(client.city_by_name(city)?, "city", city)?;
    let system = found(client.system_by_name(system)?, "system", system)?;

    let now = OffsetDateTime::now_utc();
    let filter = EventFilter {
        city: Some(city.city_id),
        system_id: Some(system.system_id),
        date_from: Some(rfc3339(now)),
        date_to: Some(rfc3339(now + Duration::days(i64::from(days)))),
    };
    let mut events = client.events(&filter)?;
    events.sort_by(|a, b| a.start_date.cmp(&b.start_date));

    println!(
        "Upcoming {} events in {} within {days} day(s):",
        system.system_name, city.city_name
    );
    if events.is_empty() {
        println!("  nothing found");
        return Ok(());
    }
    // Venue names are only needed for printing — fetched after the window
    // query so an empty window costs no extra paginated request.
    let locations: BTreeMap<u64, String> = client
        .locations()?
        .into_iter()
        .map(|location| (location.location_id, location.location_name))
        .collect();
    for event in &events {
        let location = locations.get(&event.location).cloned().unwrap_or_default();
        let line = format!(
            "  {}  {:>3}/{:<3}  {}",
            display_date(&event.start_date),
            opt(event.free_slots),
            opt(event.participant_slots),
            event.event_name
        );
        if location.is_empty() {
            println!("{line}");
        } else {
            println!("{line}  —  {location}");
        }
    }
    Ok(())
}

/// `scan`: incremental harvest of finished tournaments in a lookback
/// window. Per-event API failures warn and continue; storage failures
/// abort the run.
///
/// # Errors
///
/// When credentials are missing, the login or a dictionary lookup
/// fails, the window query fails, or a storage write fails.
pub fn scan(cfg: &Config, city: Option<&str>, days: u32, system: Option<&str>) -> Result<()> {
    let mut client = client(cfg)?;
    login(cfg, &mut client, "scan")?;

    let statuses = client.event_statuses()?;
    let harvest_ids: Vec<u64> = statuses
        .iter()
        .filter(|status| HARVEST_STATUS_CODES.contains(&status.event_status_code.as_str()))
        .map(|status| status.event_status_id)
        .collect();
    if harvest_ids.is_empty() {
        bail!(
            "the event-statuses dictionary has none of {HARVEST_STATUS_CODES:?} — did the API change?"
        );
    }
    let names = status_names(&statuses);

    let city_id = match city {
        Some(name) => Some(found(client.city_by_name(name)?, "city", name)?.city_id),
        None => None,
    };
    let system_id = match system {
        Some(name) => Some(found(client.system_by_name(name)?, "system", name)?.system_id),
        None => None,
    };
    let now = OffsetDateTime::now_utc();
    // shortcut: the window filters on start_date — a tournament that
    // started before the window but ended inside it is skipped; fine
    // while tournaments are short, revisit if multi-day events appear.
    let filter = EventFilter {
        city: city_id,
        system_id,
        date_from: Some(rfc3339(now - Duration::days(i64::from(days)))),
        date_to: Some(rfc3339(now)),
    };
    let events = client.events(&filter)?;
    println!(
        "Found {} event(s) that started within the last {days} day(s)",
        events.len()
    );
    if events.is_empty() {
        return Ok(());
    }

    let store = Store::new(cfg.data_dir.clone());
    let stored = store.save_events(&events)?;
    println!("Event records merged into data/events.json ({stored} total)");

    let finished: Vec<&Event> = events
        .iter()
        .filter(|event| harvest_ids.contains(&event.event_status))
        .collect();
    println!("{} finished with data to harvest", finished.len());

    let mut registrations = 0usize;
    let mut rosters = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;
    for event in finished {
        let id = event.event_id;
        if store.has_registrations(id) && store.has_roster(id) {
            skipped += 1;
            println!("  [{id}] {} — already stored", event.event_name);
            continue;
        }
        let status = names.get(&event.event_status).cloned().unwrap_or_default();
        println!("  [{id}] {} ({status})", event.event_name);
        if !store.has_registrations(id) {
            match client.registrations(id) {
                Ok(rows) => {
                    store.save_registrations(id, &rows)?;
                    registrations += 1;
                }
                Err(error) => {
                    tracing::warn!(event_id = id, error = %error, "registrations failed");
                    failed += 1;
                }
            }
        }
        if !store.has_roster(id) {
            match client.roster_xlsx(id, event.system_id) {
                Ok(xlsx) => {
                    store.save_roster(id, &xlsx)?;
                    rosters += 1;
                }
                Err(error) => {
                    tracing::warn!(event_id = id, error = %error, "roster export failed");
                    failed += 1;
                }
            }
        }
    }
    println!(
        "Done: +{registrations} registration file(s), +{rosters} roster(s), \
         {skipped} already stored, {failed} failed (see warnings)"
    );
    Ok(())
}

/// `event`: one tournament in depth — record, registrations, roster.
///
/// # Errors
///
/// When credentials are missing, the login, the event fetch or the
/// registrations fetch fails, or a storage write fails. A missing roster
/// export is only a warning.
pub fn event(cfg: &Config, event_id: u64) -> Result<()> {
    let mut client = client(cfg)?;
    login(cfg, &mut client, "the event command")?;

    let event = client
        .event(event_id)
        .with_context(|| format!("fetch event {event_id}"))?;
    let names = status_names(&client.event_statuses()?);
    let status = names
        .get(&event.event_status)
        .cloned()
        .unwrap_or_else(|| event.event_status.to_string());

    let store = Store::new(cfg.data_dir.clone());
    store.save_events(std::slice::from_ref(&event))?;

    println!("#{} {} ({})", event.event_id, event.event_name, status);
    println!("  starts {} (MSK)", display_date(&event.start_date));
    println!(
        "  slots: {} free of {}",
        opt(event.free_slots),
        opt(event.participant_slots)
    );

    let rows = client
        .registrations(event_id)
        .context("fetch registrations")?;
    store.save_registrations(event_id, &rows)?;
    println!(
        "  {} registration(s) -> data/registrations/{event_id}.json",
        rows.len()
    );

    // Unfinished events have no roster export yet — a warning, not an error.
    match client.roster_xlsx(event_id, event.system_id) {
        Ok(xlsx) => {
            store.save_roster(event_id, &xlsx)?;
            println!(
                "  roster export ({} bytes) -> data/rosters/{event_id}.xlsx",
                xlsx.len()
            );
        }
        Err(error) => tracing::warn!(event_id, error = %error, "roster export unavailable"),
    }

    for row in &rows {
        print_registration(row);
    }
    Ok(())
}

/// One registration as an indented block: header line + member lines.
fn print_registration(registration: &Registration) {
    let Some(info) = &registration.registration_info else {
        println!("  #{}", registration.event_registration_id);
        return;
    };
    let kind = if info.registration_type.is_empty() {
        "?"
    } else {
        info.registration_type.as_str()
    };
    match &registration.group_name {
        Some(group) if !group.is_empty() => println!(
            "  [{}] {} — {group}",
            registration.event_registration_id, kind
        ),
        _ => println!("  [{}] {}", registration.event_registration_id, kind),
    }
    for member in info
        .members
        .solo
        .iter()
        .chain(&info.members.pair)
        .chain(&info.members.team)
    {
        let name = member
            .user
            .username
            .clone()
            .unwrap_or_else(|| format!("#{}", member.user_id));
        let place = member
            .user
            .city
            .clone()
            .map(|city| format!(" ({city})"))
            .unwrap_or_default();
        let faction = member.faction.clone().unwrap_or_else(|| "-".to_owned());
        let elo = member
            .current_elo
            .map_or_else(|| "-".to_owned(), |elo| elo.to_string());
        println!("    {name}{place} — {faction}, elo {elo}");
    }
}
