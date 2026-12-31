//! Tool arguments and results. Results are compact projections of the
//! core's wire models, not the models themselves: `extra`, descriptions
//! and other lossless fields stay in the CLI's store. Every result is an
//! object — a non-object root would lose `structuredContent` on older
//! clients.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use heat_core::dates::display_date;
use heat_core::models::{Event, Member, Registration, RegistrationInfo};

/// How many days `list_events` looks ahead or back by default.
const DEFAULT_DAYS: u32 = 30;

fn default_days() -> u32 {
    DEFAULT_DAYS
}

fn default_city() -> String {
    "Москва".to_owned()
}

fn default_system() -> String {
    "wh40k".to_owned()
}

/// Which side of now `list_events` looks at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Period {
    /// Events starting within the next `days`, soonest first.
    #[default]
    Upcoming,
    /// Events that started within the last `days`, latest first.
    Past,
}

/// Arguments of `list_events`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListEventsArgs {
    /// Look ahead (`upcoming`) or back (`past`).
    #[serde(default)]
    pub period: Period,
    /// Window width in days, 1 to 366.
    #[serde(default = "default_days")]
    #[schemars(range(min = 1, max = 366))]
    pub days: u32,
    /// City name as in the HEAT dictionary, e.g. "Москва".
    #[serde(default = "default_city")]
    pub city: String,
    /// Game system: dictionary name or an alias (`wh40k`, `40k`, `aos`).
    #[serde(default = "default_system")]
    pub system: String,
}

/// Arguments of `get_event`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetEventArgs {
    /// HEAT event id: the number in the site's event URL.
    pub event_id: u64,
}

/// Arguments of `export_rosters`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExportRostersArgs {
    /// Event ids to export, 1 to 20 per call.
    #[schemars(length(min = 1, max = 20))]
    pub event_ids: Vec<u64>,
}

/// Result of `list_events`.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ListEventsOutput {
    /// The city the window was restricted to, as the dictionary spells it.
    pub city: String,
    /// The game system the window was restricted to.
    pub system: String,
    /// The period that was searched.
    pub period: Period,
    /// The window width in days.
    pub days: u32,
    /// Events in the window: upcoming soonest first, past latest first.
    pub events: Vec<EventRow>,
}

/// One event as `list_events` and `get_event` show it.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct EventRow {
    /// HEAT event id.
    pub event_id: u64,
    /// Tournament name.
    pub name: String,
    /// Start time in MSK (UTC+3), `YYYY-MM-DD HH:MM`.
    pub start_msk: String,
    /// Venue name; `null` when the dictionary has none for the id.
    pub venue: Option<String>,
    /// Free slots; `null` when the site does not track them.
    pub free_slots: Option<u64>,
    /// Total slots; `null` when the site does not track them.
    pub slots: Option<u64>,
    /// Status as the site names it (e.g. "Завершен"); the numeric id
    /// when the dictionary has no name for it.
    pub status: String,
}

impl EventRow {
    /// Project an event; `venues` and `statuses` are dictionary names by
    /// id.
    pub fn new(
        event: &Event,
        venues: &BTreeMap<u64, String>,
        statuses: &BTreeMap<u64, String>,
    ) -> Self {
        Self {
            event_id: event.event_id,
            name: event.event_name.clone(),
            start_msk: display_date(&event.start_date),
            venue: venues.get(&event.location).cloned(),
            free_slots: slots(event.free_slots),
            slots: slots(event.participant_slots),
            status: statuses
                .get(&event.event_status)
                .cloned()
                .unwrap_or_else(|| event.event_status.to_string()),
        }
    }
}

/// A slot count as the tools report it: absent or the site's negative
/// "not tracked" sentinel (seen live: -1, -3) both read as `null` — the
/// conversion fails on a negative value.
fn slots(value: Option<i64>) -> Option<u64> {
    value.and_then(|v| u64::try_from(v).ok())
}

/// Result of `get_event`.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct EventDetail {
    /// The event record.
    pub event: EventRow,
    /// Registrations of the event.
    pub registrations: Vec<RegistrationRow>,
    /// Path of the roster export under `HEAT_DATA_DIR`, when one exists
    /// already (written by `export_rosters` or the CLI's `scan` / `event`).
    pub roster_path: Option<String>,
}

/// One registration as `get_event` shows it.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct RegistrationRow {
    /// Registration id.
    pub id: u64,
    /// "solo" | "pair" | "team"; `null` when the row has no details.
    pub registration_type: Option<String>,
    /// Team name; `null` for singles or when absent.
    pub group: Option<String>,
    /// Members in seat order: solo, then pair, then team.
    pub members: Vec<MemberRow>,
}

impl RegistrationRow {
    /// Project a registration: empty strings read as absent.
    pub fn new(registration: &Registration) -> Self {
        let (registration_type, members) = match &registration.registration_info {
            Some(info) => (
                non_empty(&info.registration_type),
                seat_members(info).map(MemberRow::new).collect(),
            ),
            None => (None, Vec::new()),
        };
        Self {
            id: registration.event_registration_id,
            registration_type,
            group: registration.group_name.as_deref().and_then(non_empty),
            members,
        }
    }
}

/// One member as `get_event` shows it.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct MemberRow {
    /// Display name; `#<user_id>` when the user card has none.
    pub name: String,
    /// City as shown on the user card; `null` when absent.
    pub city: Option<String>,
    /// Faction; `null` when absent.
    pub faction: Option<String>,
    /// HEAT rating; `null` when absent.
    pub elo: Option<i64>,
}

impl MemberRow {
    fn new(member: &Member) -> Self {
        Self {
            name: member
                .user
                .username
                .clone()
                .unwrap_or_else(|| format!("#{}", member.user_id)),
            city: member.user.city.clone(),
            faction: member.faction.clone(),
            elo: member.current_elo,
        }
    }
}

/// The value unless it is empty.
fn non_empty(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

/// Seats of a registration in a stable order: solo, then pair, then team.
fn seat_members(info: &RegistrationInfo) -> impl Iterator<Item = &Member> {
    info.members
        .solo
        .iter()
        .chain(&info.members.pair)
        .chain(&info.members.team)
}

/// Result of `export_rosters`.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ExportRostersOutput {
    /// One row per requested id, in request order.
    pub exports: Vec<RosterExport>,
}

/// What happened to one event id in `export_rosters`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The roster was fetched and written.
    Saved,
    /// A roster file already existed; nothing was requested.
    Skipped,
    /// HEAT has no roster export for the event yet (typically an
    /// unfinished tournament).
    NoRostersYet,
    /// HEAT has no event with this id.
    NotFound,
    /// HEAT answered this id with another client error (see `detail`).
    Failed,
}

/// One requested id and what happened to it.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct RosterExport {
    /// The requested event id.
    pub event_id: u64,
    /// What happened.
    pub outcome: Outcome,
    /// Path of the roster file; set for `saved` and `skipped`.
    pub path: Option<String>,
    /// Size of the written file in bytes; set for `saved`.
    pub bytes: Option<usize>,
    /// Why HEAT answered `failed`: status and path.
    pub detail: Option<String>,
}

impl RosterExport {
    /// A row that says only what happened to the id.
    pub fn new(event_id: u64, outcome: Outcome) -> Self {
        Self {
            event_id,
            outcome,
            path: None,
            bytes: None,
            detail: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::*;

    fn event(id: u64, free_slots: Option<i64>, status: u64) -> Event {
        Event {
            event_id: id,
            event_name: format!("T{id}"),
            system_id: 1,
            event_status: status,
            location: 31,
            start_date: "2027-01-09T06:30:00Z".to_owned(),
            free_slots,
            participant_slots: Some(18),
            extra: BTreeMap::new(),
        }
    }

    #[test]
    fn event_row_projects_and_reads_negative_slots_as_null() {
        let names = BTreeMap::from([(9u64, "Завершен".to_owned())]);
        let venues = BTreeMap::from([(31u64, "Единорог".to_owned())]);

        let tracked = EventRow::new(&event(5, Some(-1), 9), &venues, &names);
        assert_eq!(tracked.start_msk, "2027-01-09 09:30");
        assert_eq!(tracked.free_slots, None, "the -1 sentinel reads as null");
        assert_eq!(tracked.slots, Some(18));
        assert_eq!(tracked.status, "Завершен");
        assert_eq!(tracked.venue.as_deref(), Some("Единорог"));

        let unknown = EventRow::new(&event(6, Some(-3), 42), &venues, &names);
        assert_eq!(unknown.free_slots, None);
        assert_eq!(unknown.status, "42", "no dictionary name: the id");

        let value = serde_json::to_value(&tracked).expect("serializes");
        assert_eq!(
            value,
            json!({
                "event_id": 5,
                "name": "T5",
                "start_msk": "2027-01-09 09:30",
                "venue": "Единорог",
                "free_slots": null,
                "slots": 18,
                "status": "Завершен",
            }),
            "exactly the projection, nothing else"
        );
    }

    #[test]
    fn registration_row_reads_empty_strings_as_absent() {
        let registration: Registration = serde_json::from_value(json!({
            "event_registration_id": 7,
            "group_name": "",
            "registration_info": {
                "registration_type": "",
                "members": {
                    "solo": [
                        {"user_id": 157, "user": {"username": "infinity_wait", "city": "Москва"},
                         "faction": "DA", "current_elo": 1569},
                        {"user_id": 2, "faction": null}
                    ],
                    "pair": [],
                    "team": [{"user_id": 3, "user": {"username": "teammate"}}]
                }
            }
        }))
        .expect("a well-formed row");

        let row = RegistrationRow::new(&registration);

        assert_eq!(row.id, 7);
        assert_eq!(row.registration_type, None);
        assert_eq!(row.group, None);
        assert_eq!(
            serde_json::to_value(&row.members).expect("serializes"),
            json!([
                {"name": "infinity_wait", "city": "Москва", "faction": "DA", "elo": 1569},
                {"name": "#2", "city": null, "faction": null, "elo": null},
                {"name": "teammate", "city": null, "faction": null, "elo": null},
            ]),
            "seat order solo, pair, team; no username -> #id"
        );
    }

    #[test]
    fn registration_row_without_details_has_no_members() {
        let registration: Registration = serde_json::from_value(json!({
            "event_registration_id": 8,
            "group_name": "Team Rocket"
        }))
        .expect("a row without a details block");

        let row = RegistrationRow::new(&registration);

        assert!(row.members.is_empty());
        assert_eq!(row.registration_type, None);
        assert_eq!(row.group.as_deref(), Some("Team Rocket"));
    }

    #[test]
    fn list_events_defaults_and_schema_bounds() {
        let args: ListEventsArgs = serde_json::from_value(json!({})).expect("all optional");
        assert_eq!(args.period, Period::Upcoming);
        assert_eq!(args.days, 30);
        assert_eq!(args.city, "Москва");
        assert_eq!(args.system, "wh40k");

        let schema = serde_json::to_value(schemars::schema_for!(ListEventsArgs)).expect("schema");
        let days = &schema["properties"]["days"];
        assert_eq!(days["minimum"], 1);
        assert_eq!(days["maximum"], 366);

        let ids = serde_json::to_value(schemars::schema_for!(ExportRostersArgs)).expect("schema")
            ["properties"]["event_ids"]
            .clone();
        assert_eq!(ids["minItems"], 1);
        assert_eq!(ids["maxItems"], 20);
    }
}
