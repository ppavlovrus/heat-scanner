//! The only module that talks to heat-online.ru.
//!
//! Politeness invariants (see AGENTS.md — HEAT is a small community
//! service): fully sequential requests, a global >=400 ms pause between
//! any two requests, a 30 s timeout, at most three attempts on
//! 5xx/429/network errors with a 1 s / 2 s backoff, one session
//! recovery per failing request on 401 (a refresh; with stored
//! credentials one fresh login). 4xx is never retried.

use std::thread;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;

use crate::models::{
    City, Event, EventStatus, GameSystem, Location, LoginRequest, RefreshRequest, Registration,
    TokenResponse,
};

/// Pause between any two requests (request start to request start).
const THROTTLE: Duration = Duration::from_millis(400);
/// Per-request timeout.
const TIMEOUT: Duration = Duration::from_secs(30);
/// Total attempts per request on 5xx/429/network errors.
const ATTEMPTS: u32 = 3;
/// Backoff before the first retry (doubles for the second).
const RETRY_BACKOFF: Duration = Duration::from_secs(1);
/// Page size verified live: the events endpoint served 200 in one page.
const PAGE_EVENTS: u32 = 200;
/// Registrations default to 100 on the server; stay at the documented page.
const PAGE_REGISTRATIONS: u32 = 100;
/// Dictionaries paginate like everything else.
const PAGE_DICTIONARIES: u32 = 200;
/// Safety cap against a server bug that always returns full pages.
const MAX_PAGES: usize = 100;

/// Failures of the HEAT client: every call ends in exactly one of these.
#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    /// Transport-level failure (DNS, connect, timeout, TLS) or a body
    /// that did not decode, after the retries were exhausted.
    #[error("request to HEAT failed: {0}")]
    Request(#[from] reqwest::Error),
    /// The auth endpoint answered a login or refresh with a non-success
    /// status. The body is never included: it may echo credentials.
    #[error("auth failed (HTTP {status}) while {what}")]
    Auth {
        /// HTTP status the auth endpoint answered with.
        status: u16,
        /// The step that failed: "logging in" or "refreshing the token".
        what: &'static str,
    },
    /// The single allowed session recovery did not restore access: the
    /// request was rejected with 401 again after it.
    #[error("token rejected again after the single session recovery")]
    Unauthorized,
    /// An authenticated call found neither a session nor stored
    /// credentials: nothing was sent to HEAT.
    #[error("no HEAT credentials for an authenticated request")]
    NoCredentials,
    /// A non-success status the policy does not retry (4xx other than
    /// 401, or 5xx/429 after the last attempt).
    #[error("HTTP {status} from {path}: {body}")]
    Http {
        /// HTTP status code.
        status: u16,
        /// Request path: no base URL, no query.
        path: String,
        /// Start of the response body (at most 300 characters).
        body: String,
    },
    /// A list endpoint kept returning full pages: the pagination safety
    /// cap stopped the loop.
    #[error("pagination safety cap hit ({pages} full pages of {path})")]
    TooManyPages {
        /// The cap that was hit.
        pages: usize,
        /// Request path that kept returning full pages.
        path: String,
    },
}

/// Result of every client call.
pub type ApiResult<T> = Result<T, ApiError>;

/// Optional filters for `GET /api/v1/events/`, mirroring the wire params
/// the scanner actually uses.
#[derive(Debug, Clone, Default)]
pub struct EventFilter {
    /// City id from the cities dictionary.
    pub city: Option<u64>,
    /// Game-system id from the systems dictionary.
    pub system_id: Option<u64>,
    /// RFC 3339 timestamps: the wire params are date-time, not date.
    pub date_from: Option<String>,
    /// Window end, as an RFC 3339 timestamp.
    pub date_to: Option<String>,
}

impl EventFilter {
    fn query(&self, skip: u32, limit: u32) -> Vec<(&'static str, String)> {
        let mut query = vec![("skip", skip.to_string()), ("limit", limit.to_string())];
        for (name, value) in [("city", &self.city), ("system_id", &self.system_id)] {
            if let Some(value) = value {
                query.push((name, value.to_string()));
            }
        }
        for (name, value) in [("date_from", &self.date_from), ("date_to", &self.date_to)] {
            if let Some(value) = value {
                query.push((name, value.clone()));
            }
        }
        query
    }
}

/// A skip/limit page for list endpoints without other parameters.
fn skip_limit(skip: u32, limit: u32) -> Vec<(&'static str, String)> {
    vec![("skip", skip.to_string()), ("limit", limit.to_string())]
}

/// Aliases so `wh40k` works; dictionary names always work too.
const SYSTEM_ALIASES: &[(&str, &str)] = &[
    ("wh40k", "Warhammer 40000"),
    ("40k", "Warhammer 40000"),
    ("aos", "Age of Sigmar"),
];

/// Case-insensitive dictionary lookup by name (Unicode-aware: names are
/// Russian).
fn find_by_name<T: Clone>(query: &str, items: &[T], name: fn(&T) -> &str) -> Option<T> {
    let want = query.trim().to_lowercase();
    items
        .iter()
        .find(|item| name(item).to_lowercase() == want)
        .cloned()
}

/// The HEAT API client: sequential, throttled and retrying (see the
/// module docs). Tokens and stored credentials live in memory only;
/// `Debug` is written by hand so none of them ever reach logs.
pub struct HeatClient {
    http: reqwest::blocking::Client,
    base: String,
    credentials: Option<Credentials>,
    access_token: Option<String>,
    refresh_token: Option<String>,
    last_request_at: Option<Instant>,
}

/// Account credentials a long-lived client keeps for its lazy login and
/// re-login. `Debug` is written by hand: the password is redacted.
#[derive(Clone)]
pub struct Credentials {
    /// Login email.
    pub email: String,
    /// Password; redacted in `Debug` output.
    pub password: String,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The password must never be printable via `{:?}` (and thus via
        // logs); the email is an identifier, not a secret.
        f.debug_struct("Credentials")
            .field("email", &self.email)
            .field("password", &"[redacted]")
            .finish()
    }
}

impl std::fmt::Debug for HeatClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Tokens appear as present-or-not only: they must never be
        // printable via `{:?}` (and thus via logs). Credentials print
        // through their own redacting implementation.
        f.debug_struct("HeatClient")
            .field("http", &self.http)
            .field("base", &self.base)
            .field("credentials", &self.credentials)
            .field(
                "access_token",
                &self.access_token.as_ref().map(|_| "[redacted]"),
            )
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[redacted]"),
            )
            .field("last_request_at", &self.last_request_at)
            .finish()
    }
}

/// Whether a request carries the bearer token. Required requests attach
/// it and get the single 401-driven session recovery; public requests go
/// out bare and never recover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Auth {
    /// Public endpoint: no token attached, a 401 is a plain error.
    Public,
    /// Authenticated endpoint: attach the token, recover the session
    /// once on 401.
    Required,
}

impl HeatClient {
    /// Build a client for `base_url` (a trailing slash is trimmed so path
    /// concatenation stays predictable) that announces itself as
    /// `user_agent`: each front-end passes its own product name and
    /// version. With `credentials` stored, authenticated calls log in
    /// lazily and recover a lost session with one fresh login (a
    /// long-lived server); without them only an explicit [`login`]
    /// authenticates (a CLI: one login per run). No request is made here.
    ///
    /// # Errors
    ///
    /// Fails only when the HTTP client (TLS backend included) cannot be
    /// built.
    pub fn new(
        base_url: &str,
        user_agent: &str,
        credentials: Option<Credentials>,
    ) -> ApiResult<Self> {
        let http = reqwest::blocking::Client::builder()
            .timeout(TIMEOUT)
            .user_agent(user_agent)
            .build()?;
        Ok(Self {
            http,
            base: base_url.trim_end_matches('/').to_owned(),
            credentials,
            access_token: None,
            refresh_token: None,
            last_request_at: None,
        })
    }

    /// One login: fetch and keep both tokens in memory only. Login and
    /// refresh themselves are single-shot on purpose: failing auth is
    /// loud, not retried.
    ///
    /// # Errors
    ///
    /// [`ApiError::Auth`] when the endpoint answers a non-success
    /// status; [`ApiError::Request`] on a transport or decoding failure.
    pub fn login(&mut self, email: &str, password: &str) -> ApiResult<()> {
        self.throttle();
        let response = self
            .http
            .post(format!("{}/api/v1/auth/token", self.base))
            .json(&LoginRequest {
                username: email,
                password,
            })
            .send()?;
        let status = response.status();
        if !status.is_success() {
            return Err(ApiError::Auth {
                status: status.as_u16(),
                what: "logging in",
            });
        }
        let tokens: TokenResponse = response.json()?;
        self.access_token = Some(tokens.access_token);
        self.refresh_token = Some(tokens.refresh_token);
        Ok(())
    }

    /// Exchange the refresh token; called at most once per failing request.
    fn refresh_access(&mut self) -> ApiResult<()> {
        let Some(refresh) = self.refresh_token.clone() else {
            return Err(ApiError::Unauthorized);
        };
        self.throttle();
        let response = self
            .http
            .post(format!("{}/api/v1/auth/refresh", self.base))
            .json(&RefreshRequest {
                refresh_token: &refresh,
            })
            .send()?;
        let status = response.status();
        if !status.is_success() {
            return Err(ApiError::Auth {
                status: status.as_u16(),
                what: "refreshing the token",
            });
        }
        let tokens: TokenResponse = response.json()?;
        self.access_token = Some(tokens.access_token);
        self.refresh_token = Some(tokens.refresh_token);
        Ok(())
    }

    /// Log in with the stored credentials; [`ApiError::NoCredentials`] when
    /// none are stored. No request is made in that case.
    fn login_stored(&mut self) -> ApiResult<()> {
        let Some(credentials) = self.credentials.clone() else {
            return Err(ApiError::NoCredentials);
        };
        self.login(&credentials.email, &credentials.password)
    }

    /// Restore access after a 401, at most once per request: refresh the
    /// token; when the refresh is rejected and credentials are stored,
    /// one fresh login. Without stored credentials (a CLI: one login per
    /// run) a rejected refresh is final.
    fn recover_session(&mut self) -> ApiResult<()> {
        match self.refresh_access() {
            Ok(()) => Ok(()),
            Err(error) if self.credentials.is_some() => {
                tracing::debug!(error = %error, "refresh rejected, logging in again");
                self.login_stored()
            }
            Err(error) => Err(error),
        }
    }

    /// Pause until THROTTLE has passed since the previous request.
    fn throttle(&mut self) {
        if let Some(last) = self.last_request_at {
            // checked_sub instead of a guarded `-`: a backwards clock
            // jump (never seen) must mean "no wait", not a panic.
            if let Some(wait) = THROTTLE.checked_sub(last.elapsed()) {
                thread::sleep(wait);
            }
        }
        self.last_request_at = Some(Instant::now());
    }

    /// GET with the politeness policy: `auth` decides whether the bearer
    /// token is attached (a session must then exist — stored credentials
    /// create one lazily) and whether a 401 triggers the single session
    /// recovery (a refresh, then one re-login when credentials are stored).
    fn get(
        &mut self,
        path: &str,
        query: &[(&'static str, String)],
        auth: Auth,
    ) -> ApiResult<reqwest::blocking::Response> {
        let url = format!("{}{path}", self.base);
        let mut recovered = false;
        let mut attempt: u32 = 1;
        loop {
            let token = match auth {
                Auth::Required => {
                    // Lazy login: a long-lived front-end authenticates on
                    // its first authenticated call, not at start-up.
                    if self.access_token.is_none() {
                        self.login_stored()?;
                    }
                    Some(self.access_token.clone().ok_or(ApiError::Unauthorized)?)
                }
                Auth::Public => None,
            };
            self.throttle();
            let mut request = self.http.get(&url).query(query);
            if let Some(token) = &token {
                request = request.bearer_auth(token);
            }
            let response = match request.send() {
                Ok(response) => response,
                Err(error) => {
                    if attempt >= ATTEMPTS {
                        return Err(ApiError::Request(error));
                    }
                    attempt += 1;
                    tracing::warn!(attempt, path, error = %error, "network error, backing off");
                    thread::sleep(RETRY_BACKOFF * (attempt - 1));
                    continue;
                }
            };
            let status = response.status();
            if status.as_u16() == 401 && auth == Auth::Required {
                if recovered {
                    return Err(ApiError::Unauthorized);
                }
                recovered = true;
                self.recover_session()?;
                continue;
            }
            if status.is_server_error() || status.as_u16() == 429 {
                if attempt >= ATTEMPTS {
                    return Err(ApiError::Http {
                        status: status.as_u16(),
                        path: path.to_owned(),
                        body: error_body(response),
                    });
                }
                attempt += 1;
                // shortcut: fixed 1s/2s backoff, no Retry-After parsing —
                // the 400 ms throttle makes hitting 429 unlikely at all.
                tracing::warn!(
                    attempt,
                    status = status.as_u16(),
                    path,
                    "server error, backing off"
                );
                thread::sleep(RETRY_BACKOFF * (attempt - 1));
                continue;
            }
            if !status.is_success() {
                return Err(ApiError::Http {
                    status: status.as_u16(),
                    path: path.to_owned(),
                    body: error_body(response),
                });
            }
            return Ok(response);
        }
    }

    fn get_json<T: DeserializeOwned>(
        &mut self,
        path: &str,
        query: &[(&'static str, String)],
        auth: Auth,
    ) -> ApiResult<T> {
        let response = self.get(path, query, auth)?;
        Ok(response.json()?)
    }

    /// Walk a paginated list endpoint until a short page arrives.
    fn get_all_pages<T: DeserializeOwned>(
        &mut self,
        path: &str,
        page_size: u32,
        build_query: impl Fn(u32, u32) -> Vec<(&'static str, String)>,
        auth: Auth,
    ) -> ApiResult<Vec<T>> {
        let mut items = Vec::new();
        let mut skip: u32 = 0;
        let mut pages = 0usize;
        loop {
            pages += 1;
            if pages > MAX_PAGES {
                return Err(ApiError::TooManyPages {
                    pages: MAX_PAGES,
                    path: path.to_owned(),
                });
            }
            let page: Vec<T> = self.get_json(path, &build_query(skip, page_size), auth)?;
            let fetched = page.len();
            items.extend(page);
            if fetched < usize::try_from(page_size).expect("u32 fits into usize") {
                return Ok(items);
            }
            skip += page_size;
        }
    }

    /// Public events list, filtered; walks all pages.
    ///
    /// # Errors
    ///
    /// Transport and HTTP failures; [`ApiError::TooManyPages`] when the
    /// pagination safety cap is hit.
    pub fn events(&mut self, filter: &EventFilter) -> ApiResult<Vec<Event>> {
        self.get_all_pages(
            "/api/v1/events/",
            PAGE_EVENTS,
            |skip, limit| filter.query(skip, limit),
            Auth::Public,
        )
    }

    /// One event by id (auth required).
    ///
    /// # Errors
    ///
    /// [`ApiError::NoCredentials`] without a login and without stored
    /// credentials; [`ApiError::Auth`] when HEAT rejects a login or a
    /// refresh; [`ApiError::Unauthorized`] when the single session
    /// recovery did not restore access; otherwise transport and HTTP
    /// failures.
    pub fn event(&mut self, event_id: u64) -> ApiResult<Event> {
        self.get_json(&format!("/api/v1/events/{event_id}"), &[], Auth::Required)
    }

    /// Registrations of one event (auth required); walks all pages.
    ///
    /// # Errors
    ///
    /// [`ApiError::NoCredentials`] without a login and without stored
    /// credentials; [`ApiError::Auth`] when HEAT rejects a login or a
    /// refresh; [`ApiError::Unauthorized`] when the single session
    /// recovery did not restore access; otherwise transport and HTTP
    /// failures, [`ApiError::TooManyPages`] at the safety cap.
    pub fn registrations(&mut self, event_id: u64) -> ApiResult<Vec<Registration>> {
        let path = format!("/api/v1/events/{event_id}/registrations");
        self.get_all_pages(&path, PAGE_REGISTRATIONS, skip_limit, Auth::Required)
    }

    /// Roster export: the `OpenAPI` schema is empty here, but live
    /// responses are .xlsx binaries (PK zip magic, verified).
    ///
    /// # Errors
    ///
    /// [`ApiError::NoCredentials`] without a login and without stored
    /// credentials; [`ApiError::Auth`] when HEAT rejects a login or a
    /// refresh; [`ApiError::Unauthorized`] when the single session
    /// recovery did not restore access; [`ApiError::Http`] for a 404 (no
    /// filled rosters yet) and other non-success statuses;
    /// [`ApiError::Request`] on transport failures.
    pub fn roster_xlsx(&mut self, tournament_id: u64, system_id: u64) -> ApiResult<Vec<u8>> {
        let path = format!("/api/v1/export/exporttournamentrosters/{tournament_id}");
        let query = vec![("system_id", system_id.to_string())];
        let response = self.get(&path, &query, Auth::Required)?;
        Ok(response.bytes()?.as_ref().to_vec())
    }

    /// City dictionary (paginated).
    ///
    /// # Errors
    ///
    /// Transport and HTTP failures; [`ApiError::TooManyPages`] at the
    /// safety cap.
    pub fn cities(&mut self) -> ApiResult<Vec<City>> {
        self.get_all_pages(
            "/api/v1/dictionaries/cities",
            PAGE_DICTIONARIES,
            skip_limit,
            Auth::Public,
        )
    }

    /// Game-system dictionary (4 items; a single page is plenty).
    ///
    /// # Errors
    ///
    /// Transport and HTTP failures.
    pub fn systems(&mut self) -> ApiResult<Vec<GameSystem>> {
        self.get_json("/api/v1/dictionaries/systems", &[], Auth::Public)
    }

    /// Event-status dictionary (8 items).
    ///
    /// # Errors
    ///
    /// Transport and HTTP failures.
    pub fn event_statuses(&mut self) -> ApiResult<Vec<EventStatus>> {
        self.get_json("/api/v1/dictionaries/event-statuses", &[], Auth::Public)
    }

    /// Location dictionary (paginated).
    ///
    /// # Errors
    ///
    /// Transport and HTTP failures; [`ApiError::TooManyPages`] at the
    /// safety cap.
    pub fn locations(&mut self) -> ApiResult<Vec<Location>> {
        self.get_all_pages(
            "/api/v1/dictionaries/locations",
            PAGE_DICTIONARIES,
            skip_limit,
            Auth::Public,
        )
    }

    /// City by dictionary name, case-insensitively (names are Russian);
    /// `None` when the dictionary has no such city.
    ///
    /// # Errors
    ///
    /// Transport and HTTP failures of the cities request;
    /// [`ApiError::TooManyPages`] at the safety cap.
    pub fn city_by_name(&mut self, name: &str) -> ApiResult<Option<City>> {
        Ok(find_by_name(name, &self.cities()?, |city| &city.city_name))
    }

    /// Game system by dictionary name or a known alias (`wh40k`, `40k`,
    /// `aos`), case-insensitively; `None` when nothing matches.
    ///
    /// # Errors
    ///
    /// Transport and HTTP failures of the systems request.
    pub fn system_by_name(&mut self, name: &str) -> ApiResult<Option<GameSystem>> {
        let canonical = SYSTEM_ALIASES
            .iter()
            .find_map(|(alias, full)| name.eq_ignore_ascii_case(alias).then_some(*full))
            .unwrap_or(name);
        Ok(find_by_name(canonical, &self.systems()?, |system| {
            &system.system_name
        }))
    }
}

/// Short error body for diagnostics (4xx/5xx bodies are small JSON).
fn error_body(response: reqwest::blocking::Response) -> String {
    response
        .text()
        .unwrap_or_default()
        .chars()
        .take(300)
        .collect()
}
