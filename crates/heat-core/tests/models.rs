//! Wire models against captured live responses (offline, fixtures only).

use std::collections::BTreeMap;

use heat_core::models::{
    City, Event, GameSystem, Location, LoginRequest, RefreshRequest, Registration, TokenResponse,
};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("tests/fixtures/{name}")).expect("fixture is committed")
}

#[test]
fn events_fixture_deserializes_and_keeps_unknown_fields() {
    let events: Vec<Event> = serde_json::from_str(&fixture("events.json")).expect("valid events");
    assert!(!events.is_empty());
    let first = &events[0];
    assert!(first.event_id > 0);
    assert!(!first.event_name.is_empty());
    // Fields the scanner does not interpret must survive (lossless storage).
    assert!(first.extra.contains_key("special_settings"));
    assert!(first.extra.contains_key("description"));
}

#[test]
fn events_fixture_roundtrip_preserves_everything() {
    let events: Vec<Event> = serde_json::from_str(&fixture("events.json")).expect("valid events");
    for event in &events {
        let json = serde_json::to_value(event).expect("serialize");
        let back: Event = serde_json::from_value(json).expect("deserialize back");
        assert_eq!(back.event_id, event.event_id);
        assert_eq!(back.extra.len(), event.extra.len());
    }
}

#[test]
fn registrations_fixture_deserializes_with_solo_member_details() {
    let rows: Vec<Registration> =
        serde_json::from_str(&fixture("registrations_518.json")).expect("valid registrations");
    assert_eq!(rows.len(), 17);
    let info = rows
        .iter()
        .find_map(|row| row.registration_info.as_ref())
        .expect("registration info present");
    let member = info.members.solo.first().expect("a solo member");
    assert_eq!(member.user.username.as_deref(), Some("infinity_wait"));
    assert_eq!(member.user.city.as_deref(), Some("Москва"));
    assert_eq!(member.faction.as_deref(), Some("DA"));
    assert_eq!(member.current_elo, Some(1569));
}

#[test]
fn token_fixture_keeps_user_payload_in_extra() {
    let token: TokenResponse = serde_json::from_str(&fixture("token.json")).expect("valid token");
    assert_eq!(token.access_token, "fixture-access-token");
    assert!(token.extra.contains_key("user"));
    assert!(token.extra.contains_key("expires_in"));
}

#[test]
fn debug_output_never_shows_tokens_or_passwords() {
    // Distinctive values: a leaked one cannot hide inside another field.
    let tokens = TokenResponse {
        access_token: "leak-canary-access".to_owned(),
        refresh_token: "leak-canary-refresh".to_owned(),
        extra: BTreeMap::new(),
    };
    let login = LoginRequest {
        username: "user@example.com",
        password: "leak-canary-password",
    };
    let refresh = RefreshRequest {
        refresh_token: "leak-canary-refresh",
    };
    let rendered = format!("{tokens:?} {login:?} {refresh:?}");
    for secret in [
        "leak-canary-access",
        "leak-canary-refresh",
        "leak-canary-password",
    ] {
        assert!(
            !rendered.contains(secret),
            "{secret} leaked through Debug: {rendered}"
        );
    }
    // The identifier is not a secret and stays visible: Debug is still useful.
    assert!(rendered.contains("user@example.com"), "{rendered}");
}

#[test]
fn dictionaries_deserialize() {
    let cities: Vec<City> =
        serde_json::from_str(&fixture("dictionaries_cities.json")).expect("valid cities");
    assert!(
        cities
            .iter()
            .any(|city| city.city_id == 13 && city.city_name == "Москва")
    );

    let systems: Vec<GameSystem> =
        serde_json::from_str(&fixture("dictionaries_systems.json")).expect("valid systems");
    assert!(
        systems
            .iter()
            .any(|system| system.system_name == "Warhammer 40000")
    );

    let locations: Vec<Location> =
        serde_json::from_str(&fixture("dictionaries_locations.json")).expect("valid locations");
    assert!(
        locations
            .iter()
            .any(|location| location.location_id == 31 && location.location_name == "Единорог")
    );
}
