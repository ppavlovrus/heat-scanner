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
    /// Numeric id; the number in the site's event URL.
    pub event_id: u64,
    /// Display name of the tournament.
    pub event_name: String,
    /// Game-system id from the systems dictionary.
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
    /// Total slots of the event, when the site tracks them.
    pub participant_slots: Option<i64>,
    /// Everything else the API sent, preserved verbatim (see module docs).
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// One registration row from `GET /api/v1/events/{event_id}/registrations`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Registration {
    /// Numeric id of the registration.
    pub event_registration_id: u64,
    /// Team name for team registrations.
    pub group_name: Option<String>,
    /// Absent for rows the API returns without a details block.
    pub registration_info: Option<RegistrationInfo>,
    /// Everything else the API sent, preserved verbatim (see module docs).
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// The members block of a registration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistrationInfo {
    /// "solo" | "pair" | "team", as sent by the API.
    pub registration_type: String,
    /// Seats by kind; missing blocks deserialize as empty.
    #[serde(default)]
    pub members: Members,
    /// Everything else the API sent, preserved verbatim (see module docs).
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Members by seat kind.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Members {
    /// Single players.
    #[serde(default)]
    pub solo: Vec<Member>,
    /// Two-player registrations.
    #[serde(default)]
    pub pair: Vec<Member>,
    /// Team registrations.
    #[serde(default)]
    pub team: Vec<Member>,
}

/// A player seat inside a registration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Member {
    /// Numeric id of the player.
    pub user_id: u64,
    /// Public user card; an absent block deserializes as empty.
    #[serde(default)]
    pub user: UserInfo,
    /// Faction the player registered for this event.
    pub faction: Option<String>,
    /// The player's HEAT rating, as embedded in the registration.
    pub current_elo: Option<i64>,
    /// Everything else the API sent, preserved verbatim (see module docs).
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Public user card as embedded in registrations.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UserInfo {
    /// Numeric id of the user.
    pub user_id: Option<u64>,
    /// Display name of the player.
    pub username: Option<String>,
    /// City name as shown on the user card.
    pub city: Option<String>,
    /// Everything else the API sent, preserved verbatim (see module docs).
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// `POST /api/v1/auth/token` / `refresh` success: only the tokens matter
/// to the scanner; `user`, `expires_in` etc. land in `extra`. `Debug` is
/// written by hand: tokens are redacted, never printable via `{:?}`.
#[derive(Clone, Serialize, Deserialize)]
pub struct TokenResponse {
    /// Bearer token for the regular (authed) requests.
    pub access_token: String,
    /// Token for the single refresh call; swapped on every refresh.
    pub refresh_token: String,
    /// Everything else the API sent, preserved verbatim (see module docs).
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl std::fmt::Debug for TokenResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Tokens never reach `{:?}` (and thus logs): only the redacted
        // placeholder and the preserved `extra` payload are shown.
        f.debug_struct("TokenResponse")
            .field("access_token", &"[redacted]")
            .field("refresh_token", &"[redacted]")
            .field("extra", &self.extra)
            .finish()
    }
}

/// `GET /api/v1/dictionaries/cities` item.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct City {
    /// Numeric id of the city.
    pub city_id: u64,
    /// Name as in the dictionary.
    pub city_name: String,
    /// Everything else the API sent, preserved verbatim (see module docs).
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// `GET /api/v1/dictionaries/systems` item (1 = Warhammer 40000, ...).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameSystem {
    /// Numeric id of the game system.
    pub system_id: u64,
    /// Name as in the dictionary.
    pub system_name: String,
    /// Everything else the API sent, preserved verbatim (see module docs).
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// `GET /api/v1/dictionaries/event-statuses` item.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventStatus {
    /// Numeric id that `Event::event_status` refers to.
    pub event_status_id: u64,
    /// Machine code, e.g. `finished`.
    pub event_status_code: String,
    /// Display name as in the dictionary.
    pub event_status_value: String,
    /// Everything else the API sent, preserved verbatim (see module docs).
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// `GET /api/v1/dictionaries/locations` item (venue).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Location {
    /// Numeric id of the venue.
    pub location_id: u64,
    /// Name as in the dictionary.
    pub location_name: String,
    /// Everything else the API sent, preserved verbatim (see module docs).
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Dictionary display names by status id; ids without a dictionary row
/// are simply absent.
pub fn status_names(statuses: &[EventStatus]) -> BTreeMap<u64, String> {
    statuses
        .iter()
        .map(|status| (status.event_status_id, status.event_status_value.clone()))
        .collect()
}

/// `POST /api/v1/auth/token` body (JSON, not the `OAuth2` form encoding).
#[derive(Serialize)]
pub struct LoginRequest<'a> {
    /// Credentials identifier the API authenticates: the email.
    pub username: &'a str,
    /// Secret sent once per run at login; redacted in `Debug` output.
    pub password: &'a str,
}

impl std::fmt::Debug for LoginRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The password must never be printable via `{:?}` (and thus via
        // logs); the username is an identifier, not a secret.
        f.debug_struct("LoginRequest")
            .field("username", &self.username)
            .field("password", &"[redacted]")
            .finish()
    }
}

/// `POST /api/v1/auth/refresh` body.
#[derive(Serialize)]
pub struct RefreshRequest<'a> {
    /// Token proving the refresh; swapped on every refresh. Redacted in
    /// `Debug` output.
    pub refresh_token: &'a str,
}

impl std::fmt::Debug for RefreshRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The refresh token must never be printable via `{:?}`.
        f.debug_struct("RefreshRequest")
            .field("refresh_token", &"[redacted]")
            .finish()
    }
}
