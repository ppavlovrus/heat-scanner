//! Politeness and session invariants of the HTTP layer, verified offline
//! against the mock HEAT server from `heat_core::testing`. The retry
//! sleeps and the throttle are real, so this suite takes a few seconds.

use heat_core::api::{ApiError, Credentials, HeatClient};
use heat_core::testing::{fixture, mock_server, ok, response, tokens};

/// A client without stored credentials: the CLI's one-login-per-run mode.
fn cli_client(base: &str) -> HeatClient {
    HeatClient::new(base, "heat-scanner/test", None).expect("client builds")
}

/// A client that keeps credentials, as a long-lived front-end does.
fn stored_client(base: &str, password: &str) -> HeatClient {
    HeatClient::new(
        base,
        "heat-scanner/test",
        Some(Credentials {
            email: "user@example.com".to_owned(),
            password: password.to_owned(),
        }),
    )
    .expect("client builds")
}

#[test]
fn server_errors_are_retried_up_to_three_attempts() {
    let mock = mock_server(vec![
        response("502 Bad Gateway", "{}"),
        response("502 Bad Gateway", "{}"),
        ok("[]"),
    ]);
    let mut client = cli_client(mock.base());

    let systems = client.systems().expect("the third attempt succeeds");

    assert!(systems.is_empty());
    assert_eq!(mock.requests().len(), 3);
}

#[test]
fn client_errors_are_never_retried() {
    let mock = mock_server(vec![
        response("404 Not Found", "{\"detail\":\"nope\"}"),
        ok("[]"), // must never be served
    ]);
    let mut client = cli_client(mock.base());

    let error = client.systems().expect_err("404 surfaces immediately");

    assert!(matches!(error, ApiError::Http { status: 404, .. }));
    assert_eq!(mock.requests().len(), 1);
}

#[test]
fn a_401_triggers_exactly_one_refresh_and_a_retry_with_the_new_token() {
    let mock = mock_server(vec![
        tokens("first-access", "first-refresh"),
        response("401 Unauthorized", "{\"detail\":\"expired\"}"),
        tokens("second-access", "second-refresh"),
        ok("[]"),
    ]);
    let mut client = cli_client(mock.base());
    client
        .login("user@example.com", "pw")
        .expect("mock login succeeds");

    let rows = client
        .registrations(9)
        .expect("the retry after refresh succeeds");

    assert!(rows.is_empty());
    let requests = mock.requests();
    assert_eq!(requests.len(), 4);
    assert!(
        requests[2].contains("/api/v1/auth/refresh"),
        "the third call is the refresh"
    );
    assert!(
        requests[2].contains("first-refresh"),
        "the refresh carries the old refresh token"
    );
    assert!(
        requests[3].contains("Bearer second-access"),
        "the retried request carries the new access token"
    );
}

#[test]
fn a_second_401_after_the_refresh_surfaces_unauthorized() {
    let mock = mock_server(vec![
        tokens("first-access", "first-refresh"),
        response("401 Unauthorized", "{}"),
        tokens("second-access", "second-refresh"),
        response("401 Unauthorized", "{}"),
    ]);
    let mut client = cli_client(mock.base());
    client
        .login("user@example.com", "pw")
        .expect("mock login succeeds");

    let error = client
        .registrations(9)
        .expect_err("a second 401 ends the request");

    assert!(matches!(error, ApiError::Unauthorized));
    assert_eq!(mock.requests().len(), 4);
}

#[test]
fn authenticated_calls_without_credentials_fail_before_any_request() {
    let mock = mock_server(Vec::new());
    let mut client = cli_client(mock.base());

    let error = client
        .registrations(9)
        .expect_err("no login, no credentials");

    assert!(matches!(error, ApiError::NoCredentials));
    assert!(mock.requests().is_empty(), "nothing was sent");
}

#[test]
fn the_user_agent_names_the_front_end() {
    let mock = mock_server(vec![ok("[]")]);
    let mut client =
        HeatClient::new(mock.base(), "heat-mcp/9.9-test", None).expect("client builds");

    let _ = client.systems().expect("public call succeeds");

    let requests = mock.requests();
    assert_eq!(requests.len(), 1);
    assert!(
        requests[0]
            .to_ascii_lowercase()
            .contains("user-agent: heat-mcp/9.9-test"),
        "the request announces the front-end: {}",
        requests[0]
    );
}

#[test]
fn stored_credentials_log_in_lazily_on_the_first_authenticated_call() {
    let mock = mock_server(vec![
        ok("[]"),
        tokens("lazy-access", "lazy-refresh"),
        ok("[]"),
    ]);
    let mut client = stored_client(mock.base(), "pw");

    // A public call goes out bare: no login is spent on it.
    client.systems().expect("public call succeeds");
    client
        .registrations(9)
        .expect("the lazy login authenticates the call");

    let requests = mock.requests();
    assert_eq!(requests.len(), 3);
    assert!(
        !requests[0].contains("Bearer"),
        "the public call carries no token"
    );
    assert!(
        requests[1].contains("/api/v1/auth/token"),
        "the login happens on the first authenticated call"
    );
    assert!(requests[2].contains("Bearer lazy-access"));
}

#[test]
fn a_rejected_refresh_leads_to_one_relogin_and_a_retry() {
    let mock = mock_server(vec![
        tokens("first-access", "first-refresh"),
        response("401 Unauthorized", "{}"),
        response("401 Unauthorized", "{}"),
        tokens("fresh-access", "fresh-refresh"),
        ok("[]"),
    ]);
    let mut client = stored_client(mock.base(), "pw");

    let rows = client
        .registrations(9)
        .expect("the re-login restores access");

    assert!(rows.is_empty());
    let requests = mock.requests();
    assert_eq!(requests.len(), 5, "login, call, refresh, re-login, retry");
    assert!(requests[2].contains("/api/v1/auth/refresh"));
    assert!(requests[3].contains("/api/v1/auth/token"));
    assert!(requests[4].contains("Bearer fresh-access"));
}

#[test]
fn a_second_rejection_after_the_relogin_is_final() {
    let mock = mock_server(vec![
        tokens("first-access", "first-refresh"),
        response("401 Unauthorized", "{}"),
        response("401 Unauthorized", "{}"),
        tokens("fresh-access", "fresh-refresh"),
        response("401 Unauthorized", "{}"),
    ]);
    let mut client = stored_client(mock.base(), "pw");

    let error = client
        .registrations(9)
        .expect_err("one recovery per request");

    assert!(matches!(error, ApiError::Unauthorized));
    assert_eq!(mock.requests().len(), 5, "no second recovery is attempted");
}

#[test]
fn a_rejected_lazy_login_is_not_retried() {
    let mock = mock_server(vec![
        response("401 Unauthorized", "{\"detail\":\"bad password\"}"),
        tokens("never-served", "never-served"),
    ]);
    let mut client = stored_client(mock.base(), "wrong-pw");

    let error = client
        .registrations(9)
        .expect_err("a rejected login fails the call");

    assert!(
        matches!(
            error,
            ApiError::Auth {
                status: 401,
                what: "logging in"
            }
        ),
        "got {error:?}"
    );
    assert_eq!(mock.requests().len(), 1, "login is single-shot");
}

#[test]
fn dictionary_lookups_are_case_insensitive_and_know_the_aliases() {
    let systems = fixture("dictionaries_systems.json");
    let cities = fixture("dictionaries_cities.json");
    let mock = mock_server(vec![
        ok(&systems),
        ok(&systems),
        ok(&systems),
        ok(&cities),
        ok(&cities),
    ]);
    let mut client = cli_client(mock.base());

    let wh40k = client.system_by_name("WH40K").expect("systems load");
    let aos = client
        .system_by_name("  age of sigmar ")
        .expect("systems load");
    let unknown_system = client.system_by_name("nemesis").expect("systems load");
    let moscow = client.city_by_name("москва").expect("cities load");
    let unknown_city = client
        .city_by_name("Нет такого города")
        .expect("cities load");

    assert_eq!(wh40k.map(|system| system.system_id), Some(1));
    assert_eq!(aos.map(|system| system.system_id), Some(2));
    assert!(unknown_system.is_none(), "no alias, no dictionary row");
    assert_eq!(moscow.map(|city| city.city_id), Some(13));
    assert!(unknown_city.is_none(), "an absent city resolves to None");
}

#[test]
fn debug_output_of_a_client_with_credentials_redacts_the_password() {
    let client = stored_client("http://127.0.0.1:9", "leak-canary-password");

    let rendered = format!("{client:?}");

    assert!(
        !rendered.contains("leak-canary-password"),
        "password leaked through Debug: {rendered}"
    );
    assert!(rendered.contains("user@example.com"), "{rendered}");
}
