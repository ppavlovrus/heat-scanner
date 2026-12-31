//! Wire models for the HEAT API (heat-online.ru).
//!
//! Only fields the scanner actually reads are typed; everything else the
//! API returns is preserved in an `extra` map via `#[serde(flatten)]`, so
//! records written to `data/` stay lossless when the API grows fields.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One event (tournament) from `GET /api/v1/events/`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub event_id: u64,
    pub event_name: String,
    pub system_id: u64,
    /// Numeric status; codes and display names come from the
    /// event-statuses dictionary.
    pub event_status: u64,
    /// Venue id; names come from the locations dictionary.
    pub location: u64,
    /// RFC 3339 timestamp as sent by the API.
    pub start_date: String,
    /// Signed on the wire: negative values are the site's "not tracked"
    /// sentinel (seen live: -1, -3), displayed as unknown.
    pub free_slots: Option<i64>,
    pub participant_slots: Option<i64>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// One registration row from `GET /api/v1/events/{event_id}/registrations`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Registration {
    pub event_registration_id: u64,
    pub group_name: Option<String>,
    pub registration_info: Option<RegistrationInfo>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// The members block of a registration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistrationInfo {
    /// "solo" | "pair" | "team", as sent by the API.
    pub registration_type: String,
    #[serde(default)]
    pub members: Members,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Members by seat kind.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Members {
    #[serde(default)]
    pub solo: Vec<Member>,
    #[serde(default)]
    pub pair: Vec<Member>,
    #[serde(default)]
    pub team: Vec<Member>,
}

/// A player seat inside a registration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Member {
    pub user_id: u64,
    #[serde(default)]
    pub user: UserInfo,
    pub faction: Option<String>,
    pub current_elo: Option<i64>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Public user card as embedded in registrations.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UserInfo {
    pub user_id: Option<u64>,
    pub username: Option<String>,
    pub city: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// `POST /api/v1/auth/token` / `refresh` success: only the tokens matter
/// to the scanner; `user`, `expires_in` etc. land in `extra`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    pub refresh_token: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// `GET /api/v1/dictionaries/cities` item.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct City {
    pub city_id: u64,
    pub city_name: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// `GET /api/v1/dictionaries/systems` item (1 = Warhammer 40000, ...).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameSystem {
    pub system_id: u64,
    pub system_name: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// `GET /api/v1/dictionaries/event-statuses` item.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventStatus {
    pub event_status_id: u64,
    pub event_status_code: String,
    pub event_status_value: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// `GET /api/v1/dictionaries/locations` item (venue).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Location {
    pub location_id: u64,
    pub location_name: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// `POST /api/v1/auth/token` body (JSON, not the OAuth2 form encoding).
#[derive(Serialize)]
pub struct LoginRequest<'a> {
    pub username: &'a str,
    pub password: &'a str,
}

/// `POST /api/v1/auth/refresh` body.
#[derive(Serialize)]
pub struct RefreshRequest<'a> {
    pub refresh_token: &'a str,
}
