//! Store behavior on temp dirs (offline).

use std::collections::BTreeMap;
use std::path::PathBuf;

use heat_scanner::models::{Event, Registration};
use heat_scanner::store::Store;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("heat-scanner-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // Intentionally not created: the store must handle a missing root
    // (first run on a fresh checkout).
    dir
}

fn event(id: u64, name: &str) -> Event {
    Event {
        event_id: id,
        event_name: name.to_owned(),
        system_id: 1,
        event_status: 9,
        location: 5,
        start_date: "2026-12-05T09:00:00Z".to_owned(),
        free_slots: Some(0),
        participant_slots: Some(18),
        extra: BTreeMap::new(),
    }
}

#[test]
fn save_events_merges_by_id_across_runs_and_leaves_no_tmp() {
    let dir = temp_dir("merge");
    let store = Store::new(&dir);

    store
        .save_events(&[event(1, "first"), event(2, "v1")])
        .expect("first save");
    store
        .save_events(&[event(2, "v2"), event(3, "third")])
        .expect("second save");

    let text = std::fs::read_to_string(dir.join("events.json")).expect("read index");
    let index: BTreeMap<u64, serde_json::Value> = serde_json::from_str(&text).expect("parse index");
    assert_eq!(index.len(), 3);
    assert_eq!(
        index
            .get(&2)
            .expect("event 2 present")
            .get("event_name")
            .and_then(|value| value.as_str()),
        Some("v2")
    );
    assert!(
        !dir.join("events.tmp").exists(),
        "atomic write cleans up its tmp file"
    );
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn save_events_fails_closed_on_a_corrupt_index() {
    let dir = temp_dir("corrupt");
    std::fs::create_dir_all(&dir).expect("create dir for the seeded file");
    std::fs::write(dir.join("events.json"), b"{not json").expect("seed corrupt index");
    let store = Store::new(&dir);
    let error = store
        .save_events(&[event(1, "x")])
        .expect_err("corrupt index must not be overwritten");
    assert!(
        error.to_string().contains("parse"),
        "error explains the parse failure: {error}"
    );
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn registrations_and_rosters_roundtrip_with_skip_semantics() {
    let dir = temp_dir("files");
    let store = Store::new(&dir);

    assert!(!store.has_registrations(518));
    store
        .save_registrations(518, &[])
        .expect("save registrations");
    assert!(store.has_registrations(518));

    let roster = vec![0x50u8, 0x4b, 0x03, 0x04, 42];
    assert!(!store.has_roster(518));
    store.save_roster(518, &roster).expect("save roster");
    assert!(store.has_roster(518));

    let stored = std::fs::read(dir.join("rosters").join("518.xlsx")).expect("read roster");
    assert_eq!(stored, roster);
    assert!(!dir.join("rosters").join("518.tmp").exists());
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn registrations_content_roundtrips_through_the_store() {
    let dir = temp_dir("content");
    let store = Store::new(&dir);
    let source = std::fs::read_to_string("tests/fixtures/registrations_518.json").expect("fixture");
    let rows: Vec<Registration> = serde_json::from_str(&source).expect("parse fixture");

    store.save_registrations(518, &rows).expect("save");

    let stored =
        std::fs::read_to_string(dir.join("registrations").join("518.json")).expect("read back");
    let back: Vec<Registration> = serde_json::from_str(&stored).expect("parse back");
    assert_eq!(back.len(), rows.len());
    assert_eq!(back[0].event_registration_id, rows[0].event_registration_id);
    std::fs::remove_dir_all(&dir).expect("cleanup");
}
