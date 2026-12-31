//! The three tools over the in-memory transport, against the mock HEAT
//! server of `heat_core::testing`. The throttle and the retry backoffs
//! are real, so this suite takes a few seconds.

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::{DummyClient, temp_dir};
use heat_core::api::{Credentials, HeatClient};
use heat_core::store::Store;
use heat_core::testing::{MockServer, fixture, mock_server, ok, response, tokens};
use heat_mcp::dto::{EventDetail, ExportRostersOutput, ListEventsOutput, Outcome, Period};
use heat_mcp::server::HeatMcp;
use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult, Tool};
use rmcp::service::{RoleClient, RunningService};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// A running server over the in-memory transport, its client, the mock
/// it talks to and its data directory.
struct Harness {
    client: RunningService<RoleClient, DummyClient>,
    server: tokio::task::JoinHandle<anyhow::Result<()>>,
    mock: MockServer,
    data_dir: PathBuf,
}

async fn start(responses: Vec<String>, data_dir: PathBuf, password: Option<&str>) -> Harness {
    let mock = mock_server(responses);
    let credentials = password.map(|password| Credentials {
        email: "user@example.com".to_owned(),
        password: password.to_owned(),
    });
    // reqwest's blocking client must not be built on a runtime thread
    // (reqwest panics); the blocking pool is a legal place. The binary
    // itself builds it before its runtime starts (see `main.rs`), which
    // the e2e test exercises.
    let base = mock.base().to_owned();
    let heat =
        tokio::task::spawn_blocking(move || HeatClient::new(&base, "heat-mcp/test", credentials))
            .await
            .expect("the blocking task runs")
            .expect("client builds");
    let server = HeatMcp::new(heat, &data_dir);
    let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);
    let server = tokio::spawn(async move {
        server.serve(server_transport).await?.waiting().await?;
        anyhow::Ok(())
    });
    let client = DummyClient
        .serve(client_transport)
        .await
        .expect("the client side starts");
    Harness {
        client,
        server,
        mock,
        data_dir,
    }
}

impl Harness {
    /// Call a tool; the raw result, whatever `isError` says.
    async fn raw(&mut self, name: &str, arguments: Value) -> CallToolResult {
        self.client
            .call_tool(
                CallToolRequestParams::new(name.to_owned())
                    .with_arguments(arguments.as_object().expect("object arguments").clone()),
            )
            .await
            .unwrap_or_else(|error| {
                panic!("{name} must answer with a tool result, got a protocol error: {error}")
            })
    }

    /// Call a tool that must succeed and decode its structured content.
    async fn ok<T: DeserializeOwned>(&mut self, name: &str, arguments: Value) -> T {
        let result = self.raw(name, arguments).await;
        assert_ne!(
            result.is_error,
            Some(true),
            "{name} failed: {:?}",
            result.content
        );
        result
            .into_typed()
            .unwrap_or_else(|error| panic!("{name} must return structured content: {error}"))
    }

    /// Call a tool that must fail and return its error text.
    async fn err(&mut self, name: &str, arguments: Value) -> String {
        let result = self.raw(name, arguments).await;
        assert_eq!(
            result.is_error,
            Some(true),
            "{name} unexpectedly succeeded: {:?}",
            result.content
        );
        result
            .content
            .first()
            .and_then(|block| block.as_text())
            .map(|text| text.text.clone())
            .expect("the error is text")
    }

    /// End the session: the client leaves, the server task finishes.
    async fn finish(self) {
        let Self {
            client,
            server,
            mock: _,
            data_dir: _,
        } = self;
        client.cancel().await.expect("cancel");
        tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .expect("the server ends once the client left")
            .expect("the server task")
            .expect("serve");
    }
}

/// A captured fixture served as a `200 OK` response.
fn fixture_ok(name: &str) -> String {
    ok(&fixture(name))
}

/// The first event of the `events.json` fixture as a single-event body.
fn first_event() -> String {
    let events: Value = serde_json::from_str(&fixture("events.json")).expect("fixture is JSON");
    events[0].to_string()
}

/// Its `event_name`.
fn first_event_name() -> String {
    let events: Value = serde_json::from_str(&fixture("events.json")).expect("fixture is JSON");
    events[0]["event_name"].as_str().expect("name").to_owned()
}

/// A minimal event body the export flow accepts.
fn event_body(id: u64) -> String {
    format!(
        r#"{{"event_id":{id},"event_name":"T{id}","system_id":1,"event_status":9,"location":31,"start_date":"2027-01-09T06:30:00Z"}}"#
    )
}

/// `date_from` and `date_to` of a raw events request, decoded. The
/// encoder writes `:` as `%3A`.
fn wire_window(request: &str) -> (OffsetDateTime, OffsetDateTime) {
    let line = request.lines().next().expect("a request line");
    let query = line
        .split_once('?')
        .expect("a query")
        .1
        .split(" HTTP/")
        .next()
        .expect("the query runs to the protocol part")
        .to_owned();
    let decode = |name: &str| {
        let raw = query
            .split('&')
            .find_map(|pair| pair.strip_prefix(&format!("{name}=")))
            .unwrap_or_else(|| panic!("no {name} in {query}"));
        OffsetDateTime::parse(&raw.replace("%3A", ":"), &Rfc3339)
            .unwrap_or_else(|error| panic!("{name}={raw} is not RFC 3339: {error}"))
    };
    (decode("date_from"), decode("date_to"))
}

#[tokio::test]
async fn tools_list_advertises_three_tools_with_honest_annotations() {
    let h = start(vec![], temp_dir("tools-list"), None).await;

    let tools = h.client.list_tools(None).await.expect("tools/list works");
    let by_name: BTreeMap<&str, &Tool> = tools
        .tools
        .iter()
        .map(|tool| (tool.name.as_ref(), tool))
        .collect();
    assert_eq!(
        by_name.keys().copied().collect::<Vec<_>>(),
        ["export_rosters", "get_event", "list_events"]
    );
    for name in ["list_events", "get_event"] {
        let annotations = by_name[name].annotations.as_ref().expect("annotated");
        assert_eq!(annotations.read_only_hint, Some(true), "{name}");
        assert_eq!(annotations.idempotent_hint, Some(true), "{name}");
    }
    let export = by_name["export_rosters"]
        .annotations
        .as_ref()
        .expect("annotated");
    assert_eq!(export.read_only_hint, Some(false), "it writes files");
    assert_eq!(
        export.destructive_hint,
        Some(false),
        "existing rosters are skipped, nothing is destroyed"
    );
    assert_eq!(export.idempotent_hint, Some(true));
    assert!(
        by_name["export_rosters"].output_schema.is_some(),
        "structured output is declared"
    );
    assert!(
        by_name["export_rosters"]
            .description
            .as_ref()
            .is_some_and(|description| description.contains("HEAT_DATA_DIR")),
        "the description says where files land"
    );
    // The argument bounds reach the client.
    let days = &by_name["list_events"].input_schema["properties"]["days"];
    assert_eq!(days["minimum"], 1);
    assert_eq!(days["maximum"], 366);
    let ids = &by_name["export_rosters"].input_schema["properties"]["event_ids"];
    assert_eq!(ids["minItems"], 1);
    assert_eq!(ids["maxItems"], 20);

    h.finish().await;
}

/// The five responses of one `list_events` call over a non-empty window.
fn dictionaries() -> Vec<String> {
    vec![
        fixture_ok("dictionaries_cities.json"),
        fixture_ok("dictionaries_systems.json"),
        fixture_ok("events.json"),
        fixture_ok("dictionaries_locations.json"),
        fixture_ok("dictionaries_event_statuses.json"),
    ]
}

/// The events request of a `list_events` call, as recorded by the mock.
fn events_request(mock: &MockServer) -> String {
    mock.requests()
        .into_iter()
        .find(|request| request.contains("/api/v1/events/"))
        .expect("an events request")
}

#[tokio::test]
async fn list_events_projects_upcoming_rows_in_msk_over_a_window_from_now() {
    let mut h = start(dictionaries(), temp_dir("list-upcoming"), None).await;

    let before = OffsetDateTime::now_utc();
    let result = h.raw("list_events", json!({"days": 14})).await;
    let after = OffsetDateTime::now_utc();
    assert_eq!(result.is_error, Some(false), "{:?}", result.content);
    let structured = result
        .structured_content
        .clone()
        .expect("structured content");
    assert_eq!(structured["city"], "Москва");
    assert_eq!(structured["system"], "Warhammer 40000");
    assert_eq!(structured["period"], "upcoming");
    assert_eq!(structured["days"], 14);
    let rows = structured["events"].as_array().expect("events array");
    let ids: Vec<u64> = rows
        .iter()
        .map(|row| row["event_id"].as_u64().expect("id"))
        .collect();
    assert_eq!(ids, [473, 511, 555, 533, 550, 487], "soonest first");
    let mut keys: Vec<&str> = rows[0]
        .as_object()
        .expect("a row object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "event_id",
            "free_slots",
            "name",
            "slots",
            "start_msk",
            "status",
            "venue"
        ],
        "the projection only: no lossless extra"
    );
    assert_eq!(
        rows[0],
        json!({
            "event_id": 473,
            "name": "WWT ONLINE - AoS 1",
            "start_msk": "2026-11-30 12:00",
            "venue": "TTS",
            "free_slots": 375,
            "slots": 400,
            "status": "Завершен",
        })
    );
    assert_eq!(rows[1]["free_slots"], Value::Null, "the -3 sentinel");
    assert_eq!(rows[5]["free_slots"], Value::Null, "the -1 sentinel");
    assert_eq!(
        rows[2]["start_msk"], "2026-12-24 18:00",
        "UTC 15:00 is MSK 18:00"
    );
    assert_eq!(rows[2]["venue"], "Единорог");
    assert_eq!(rows[2]["status"], "Регистрация открыта");

    // The wire window: the default city and system, two weeks from now.
    let upcoming = events_request(&h.mock);
    assert!(upcoming.contains("city=13"), "{upcoming}");
    assert!(upcoming.contains("system_id=1"), "{upcoming}");
    let (from, to) = wire_window(&upcoming);
    assert!(
        before <= from && from <= after,
        "upcoming starts now: {from}"
    );
    assert_eq!((to - from).whole_seconds(), 14 * 86_400);
    assert_eq!(h.mock.requests().len(), 5);

    h.finish().await;
}

#[tokio::test]
async fn list_events_past_reads_latest_first_and_ends_now() {
    let mut h = start(dictionaries(), temp_dir("list-past"), None).await;

    let before = OffsetDateTime::now_utc();
    let out: ListEventsOutput = h
        .ok("list_events", json!({"period": "past", "days": 3}))
        .await;
    let after = OffsetDateTime::now_utc();

    assert_eq!(out.period, Period::Past);
    assert_eq!(out.days, 3);
    let ids: Vec<u64> = out.events.iter().map(|row| row.event_id).collect();
    assert_eq!(ids, [487, 550, 533, 555, 511, 473], "latest first");
    let (from, to) = wire_window(&events_request(&h.mock));
    assert!(before <= to && to <= after, "past ends now: {to}");
    assert_eq!((to - from).whole_seconds(), 3 * 86_400);

    h.finish().await;
}

#[tokio::test]
async fn list_events_rejects_bad_arguments_and_unknown_names() {
    let mut h = start(
        vec![fixture_ok("dictionaries_cities.json")],
        temp_dir("args"),
        None,
    )
    .await;

    // A wrong type never reaches the tool: rmcp answers it itself, as a
    // tool error the client receives as a result — not a protocol error.
    let error = h.err("list_events", json!({"days": "many"})).await;
    assert!(
        error.contains("failed to deserialize parameters"),
        "{error}"
    );
    assert!(h.mock.requests().is_empty(), "nothing was requested");

    let error = h.err("list_events", json!({"days": 400})).await;
    assert!(error.contains("days must be 1 to 366, got 400"), "{error}");
    assert!(h.mock.requests().is_empty(), "nothing was requested");

    let error = h.err("list_events", json!({"city": "Ноунейм"})).await;
    assert!(
        error.contains("city \"Ноунейм\" is not in the HEAT dictionary"),
        "{error}"
    );
    assert_eq!(h.mock.requests().len(), 1, "only the cities dictionary");

    h.finish().await;
}

#[tokio::test]
async fn get_event_reports_registrations_and_the_roster_path_once_it_exists() {
    let round = || {
        vec![
            ok(&first_event()),
            fixture_ok("dictionaries_event_statuses.json"),
            fixture_ok("dictionaries_locations.json"),
            fixture_ok("registrations_518.json"),
        ]
    };
    let mut responses = vec![tokens("access", "refresh")];
    responses.extend(round());
    responses.extend(round());
    let mut h = start(responses, temp_dir("detail"), Some("pw")).await;

    let before: EventDetail = h.ok("get_event", json!({"event_id": 555})).await;
    assert_eq!(before.roster_path, None);
    assert_eq!(before.event.event_id, 555);
    assert_eq!(before.event.name, first_event_name());
    assert_eq!(before.event.venue.as_deref(), Some("Единорог"));
    assert_eq!(before.event.status, "Регистрация открыта");
    assert_eq!(before.registrations.len(), 17);
    let first = &before.registrations[0];
    assert_eq!(first.id, 10029);
    assert_eq!(first.registration_type.as_deref(), Some("solo"));
    assert_eq!(first.group, None);
    assert_eq!(first.members.len(), 1);
    assert_eq!(first.members[0].name, "infinity_wait");
    assert_eq!(first.members[0].city.as_deref(), Some("Москва"));
    assert_eq!(first.members[0].faction.as_deref(), Some("DA"));
    assert_eq!(first.members[0].elo, Some(1569));

    // As the CLI's `scan` leaves it.
    let store = Store::new(&h.data_dir);
    store.save_roster(555, b"PK").expect("a roster file");
    let expected = store.roster_path(555).to_string_lossy().into_owned();
    let after: EventDetail = h.ok("get_event", json!({"event_id": 555})).await;
    assert_eq!(after.roster_path.as_deref(), Some(expected.as_str()));
    assert_eq!(
        h.mock.requests().len(),
        9,
        "one login, four requests per call"
    );

    h.finish().await;
}

#[tokio::test]
async fn authenticated_tools_without_credentials_fail_without_a_request() {
    let mut h = start(vec![], temp_dir("no-creds"), None).await;

    let error = h.err("get_event", json!({"event_id": 1})).await;
    assert!(error.contains("no HEAT credentials"), "{error}");
    let error = h.err("export_rosters", json!({"event_ids": [1]})).await;
    assert!(error.contains("HEAT_PASSWORD_FILE"), "{error}");
    assert!(h.mock.requests().is_empty(), "nothing was sent to HEAT");

    h.finish().await;
}

#[tokio::test]
async fn an_expired_token_is_refreshed_once_and_the_call_retried() {
    let mut h = start(
        vec![
            tokens("old-access", "refresh-1"),
            response("401 Unauthorized", "{\"detail\":\"expired\"}"),
            tokens("new-access", "refresh-2"),
            ok(&first_event()),
            fixture_ok("dictionaries_event_statuses.json"),
            fixture_ok("dictionaries_locations.json"),
            fixture_ok("registrations_518.json"),
        ],
        temp_dir("refresh"),
        Some("pw"),
    )
    .await;

    let _: EventDetail = h.ok("get_event", json!({"event_id": 555})).await;

    let requests = h.mock.requests();
    assert_eq!(requests.len(), 7);
    assert!(
        requests[0].contains("/api/v1/auth/token"),
        "lazy login first"
    );
    assert!(requests[1].contains("/api/v1/events/555"));
    assert!(requests[1].contains("Bearer old-access"), "{}", requests[1]);
    assert!(requests[2].contains("/api/v1/auth/refresh"));
    assert!(requests[2].contains("refresh-1"), "{}", requests[2]);
    assert!(requests[3].contains("/api/v1/events/555"));
    assert!(requests[3].contains("Bearer new-access"), "{}", requests[3]);

    h.finish().await;
}

#[tokio::test]
async fn export_rosters_reports_each_id_and_leaves_existing_files_alone() {
    let data_dir = temp_dir("export");
    let store = Store::new(&data_dir);
    store
        .save_roster(2, b"existing")
        .expect("a roster for id 2");
    let mut h = start(
        vec![
            tokens("access", "refresh"),
            ok(&event_body(1)),
            ok("roster-one"),
            ok(&event_body(3)),
            response("404 Not Found", "{\"detail\":\"no rosters yet\"}"),
            response("404 Not Found", "{\"detail\":\"no such event\"}"),
            ok(&event_body(5)),
            response("403 Forbidden", "{\"detail\":\"forbidden\"}"),
        ],
        data_dir.clone(),
        Some("pw"),
    )
    .await;

    let out: ExportRostersOutput = h
        .ok("export_rosters", json!({"event_ids": [1, 2, 3, 4, 5]}))
        .await;

    let outcomes: Vec<(u64, Outcome)> = out
        .exports
        .iter()
        .map(|export| (export.event_id, export.outcome))
        .collect();
    assert_eq!(
        outcomes,
        [
            (1, Outcome::Saved),
            (2, Outcome::Skipped),
            (3, Outcome::NoRostersYet),
            (4, Outcome::NotFound),
            (5, Outcome::Failed),
        ]
    );
    let one = &out.exports[0];
    let written = store.roster_path(1).to_string_lossy().into_owned();
    assert_eq!(one.path.as_deref(), Some(written.as_str()));
    assert_eq!(one.bytes, Some("roster-one".len()));
    assert_eq!(
        std::fs::read(store.roster_path(1)).expect("written"),
        b"roster-one"
    );
    let two = &out.exports[1];
    let kept = store.roster_path(2).to_string_lossy().into_owned();
    assert_eq!(two.path.as_deref(), Some(kept.as_str()));
    assert_eq!(two.bytes, None);
    assert_eq!(
        std::fs::read(store.roster_path(2)).expect("untouched"),
        b"existing"
    );
    for id in [3, 4, 5] {
        assert!(!store.has_roster(id), "nothing written for {id}");
    }
    let detail = out.exports[4]
        .detail
        .as_deref()
        .expect("a detail for failed");
    assert!(
        detail.contains("403") && detail.contains("/exporttournamentrosters/5"),
        "{detail}"
    );
    assert_eq!(h.mock.requests().len(), 8, "one login, then seven requests");

    // Bounds are checked before any request.
    let error = h.err("export_rosters", json!({"event_ids": []})).await;
    assert!(error.contains("must hold 1 to 20 ids, got 0"), "{error}");
    let too_many: Vec<u64> = (1..=21).collect();
    let error = h
        .err("export_rosters", json!({"event_ids": too_many}))
        .await;
    assert!(error.contains("must hold 1 to 20 ids, got 21"), "{error}");
    assert_eq!(h.mock.requests().len(), 8);

    h.finish().await;
}

#[tokio::test]
async fn heat_outages_are_tool_errors_and_the_server_lives_on() {
    let data_dir = temp_dir("outage");
    let outage = || response("502 Bad Gateway", "{}");
    let mut h = start(
        vec![
            tokens("access", "refresh"),
            outage(),
            outage(),
            outage(),
            fixture_ok("dictionaries_cities.json"),
            fixture_ok("dictionaries_systems.json"),
            ok("[]"),
            outage(),
            outage(),
            outage(),
        ],
        data_dir.clone(),
        Some("pw"),
    )
    .await;

    let error = h.err("get_event", json!({"event_id": 1})).await;
    assert!(
        error.contains("HTTP 502 from /api/v1/events/1"),
        "status and path, no body noise: {error}"
    );

    // The session survived the outage: no new login, defaults apply.
    let out: ListEventsOutput = h.ok("list_events", json!({})).await;
    assert_eq!(out.period, Period::Upcoming);
    assert_eq!(out.days, 30);
    assert_eq!(out.city, "Москва");
    assert_eq!(out.system, "Warhammer 40000");
    assert!(out.events.is_empty());

    let error = h.err("export_rosters", json!({"event_ids": [1, 2]})).await;
    assert!(error.contains("502"), "{error}: an outage aborts the call");
    let store = Store::new(&data_dir);
    assert!(!store.has_roster(1) && !store.has_roster(2));
    assert_eq!(
        h.mock.requests().len(),
        10,
        "login, event x3, cities, systems, events, event x3: the second id was never tried"
    );

    h.finish().await;
}

#[tokio::test]
async fn rate_limiting_aborts_the_export_instead_of_failing_each_id() {
    // A 429 that outlives the core's retries says HEAT is throttling this
    // server, not rejecting one event: the call aborts, and the remaining
    // ids are not tried against a service that is already saying "slow
    // down". The responses for the second id are there for a regression:
    // an implementation that files the 429 as this id's own failure
    // would go on and use them.
    let data_dir = temp_dir("throttled");
    let throttled = || response("429 Too Many Requests", "{}");
    let mut h = start(
        vec![
            tokens("access", "refresh"),
            throttled(),
            throttled(),
            throttled(),
            ok(&event_body(2)),
            ok("PK"),
        ],
        data_dir.clone(),
        Some("pw"),
    )
    .await;

    let error = h.err("export_rosters", json!({"event_ids": [1, 2]})).await;
    assert!(
        error.contains("429 to /api/v1/events/1") && error.contains("wait before calling again"),
        "{error}"
    );
    assert_eq!(
        h.mock.requests().len(),
        4,
        "one login, three attempts at the first id: the second id was never tried"
    );
    let store = Store::new(&data_dir);
    assert!(!store.has_roster(1) && !store.has_roster(2));

    h.finish().await;
}

#[tokio::test]
async fn parallel_calls_reach_heat_one_request_at_a_time() {
    let data_dir = temp_dir("parallel");
    let body = event_body(1);
    let mut responses = vec![tokens("access", "refresh")];
    responses.extend(std::iter::repeat_n(ok(&body), 6));
    let h = start(responses, data_dir.clone(), Some("pw")).await;

    let request = |id: u64| {
        CallToolRequestParams::new("export_rosters".to_owned()).with_arguments(
            json!({"event_ids": [id]})
                .as_object()
                .expect("object")
                .clone(),
        )
    };
    let started = Instant::now();
    let results = tokio::join!(
        h.client.call_tool(request(1)),
        h.client.call_tool(request(2)),
        h.client.call_tool(request(3)),
    );
    let elapsed = started.elapsed();

    for (id, result) in [(1, results.0), (2, results.1), (3, results.2)] {
        let result = result.expect("the call completes");
        assert_eq!(result.is_error, Some(false), "{id}: {:?}", result.content);
        let out: ExportRostersOutput = result.into_typed().expect("structured content");
        assert_eq!(out.exports[0].outcome, Outcome::Saved, "id {id}");
    }
    assert_eq!(h.mock.requests().len(), 7, "one login, two requests per id");
    // Serialized, the six throttled gaps take at least 2.4 s. The floor
    // sits 600 ms lower so that timer and scheduling slack on a loaded
    // machine cannot fail a correct run; it still catches an
    // unsynchronized one, whose requests overlap and finish far sooner.
    assert!(
        elapsed >= Duration::from_millis(1_800),
        "{elapsed:?}: six throttled gaps take at least 2.4 s when serialized"
    );
    let store = Store::new(&data_dir);
    for id in [1, 2, 3] {
        assert!(store.has_roster(id), "roster {id} written");
    }

    h.finish().await;
}
