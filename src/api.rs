//! The only module that talks to heat-online.ru.
//!
//! Politeness invariants (see AGENTS.md — HEAT is a small community
//! service): fully sequential requests, a global >=400 ms pause between
//! any two requests, a 30 s timeout, at most three attempts on
//! 5xx/429/network errors with a 1 s / 2 s backoff, exactly one token
//! refresh per failing request on 401. 4xx is never retried.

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

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("request to HEAT failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("auth failed (HTTP {status}) while {what}")]
    Auth { status: u16, what: &'static str },
    #[error("token rejected: a refresh did not restore access")]
    Unauthorized,
    #[error("HTTP {status} from {path}: {body}")]
    Http {
        status: u16,
        path: String,
        body: String,
    },
    #[error("pagination safety cap hit ({pages} full pages of {path})")]
    TooManyPages { pages: usize, path: String },
}

pub type ApiResult<T> = Result<T, ApiError>;

/// Optional filters for `GET /api/v1/events/`, mirroring the wire params
/// the scanner actually uses.
#[derive(Debug, Clone, Default)]
pub struct EventFilter {
    pub city: Option<u64>,
    pub system_id: Option<u64>,
    /// RFC 3339 timestamps: the wire params are date-time, not date.
    pub date_from: Option<String>,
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

pub struct HeatClient {
    http: reqwest::blocking::Client,
    base: String,
    access_token: Option<String>,
    refresh_token: Option<String>,
    last_request_at: Option<Instant>,
}

impl HeatClient {
    pub fn new(base_url: &str) -> ApiResult<Self> {
        let http = reqwest::blocking::Client::builder()
            .timeout(TIMEOUT)
            .user_agent(concat!("heat-scanner/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            http,
            base: base_url.trim_end_matches('/').to_owned(),
            access_token: None,
            refresh_token: None,
            last_request_at: None,
        })
    }

    /// One login per run: fetch and keep both tokens in memory only.
    /// Login and refresh are single-shot on purpose: failing auth is
    /// loud, not retried (a transient 5xx here ends the run).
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

    /// Pause until THROTTLE has passed since the previous request.
    fn throttle(&mut self) {
        if let Some(last) = self.last_request_at {
            let elapsed = last.elapsed();
            if elapsed < THROTTLE {
                thread::sleep(THROTTLE - elapsed);
            }
        }
        self.last_request_at = Some(Instant::now());
    }

    /// GET with the politeness policy: `auth` attaches the bearer token
    /// and requires a login to exist.
    fn get(
        &mut self,
        path: &str,
        query: &[(&'static str, String)],
        auth: bool,
    ) -> ApiResult<reqwest::blocking::Response> {
        let url = format!("{}{path}", self.base);
        let mut refreshed = false;
        let mut attempt: u32 = 1;
        loop {
            let token = if auth {
                Some(self.access_token.clone().ok_or(ApiError::Unauthorized)?)
            } else {
                None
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
            if status.as_u16() == 401 && auth {
                if refreshed {
                    return Err(ApiError::Unauthorized);
                }
                refreshed = true;
                self.refresh_access()?;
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
        auth: bool,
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
        auth: bool,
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
            if fetched < page_size as usize {
                return Ok(items);
            }
            skip += page_size;
        }
    }

    /// Public events list, filtered; walks all pages.
    pub fn events(&mut self, filter: &EventFilter) -> ApiResult<Vec<Event>> {
        self.get_all_pages(
            "/api/v1/events/",
            PAGE_EVENTS,
            |skip, limit| filter.query(skip, limit),
            false,
        )
    }

    /// One event by id.
    pub fn event(&mut self, event_id: u64) -> ApiResult<Event> {
        self.get_json(&format!("/api/v1/events/{event_id}"), &[], true)
    }

    /// Registrations of one event; walks all pages.
    pub fn registrations(&mut self, event_id: u64) -> ApiResult<Vec<Registration>> {
        let path = format!("/api/v1/events/{event_id}/registrations");
        self.get_all_pages(&path, PAGE_REGISTRATIONS, skip_limit, true)
    }

    /// Roster export: the OpenAPI schema is empty here, but live
    /// responses are .xlsx binaries (PK zip magic, verified).
    pub fn roster_xlsx(&mut self, tournament_id: u64, system_id: u64) -> ApiResult<Vec<u8>> {
        let path = format!("/api/v1/export/exporttournamentrosters/{tournament_id}");
        let query = vec![("system_id", system_id.to_string())];
        let response = self.get(&path, &query, true)?;
        Ok(response.bytes()?.as_ref().to_vec())
    }

    /// City dictionary (paginated).
    pub fn cities(&mut self) -> ApiResult<Vec<City>> {
        self.get_all_pages(
            "/api/v1/dictionaries/cities",
            PAGE_DICTIONARIES,
            skip_limit,
            false,
        )
    }

    /// Game-system dictionary (4 items; a single page is plenty).
    pub fn systems(&mut self) -> ApiResult<Vec<GameSystem>> {
        self.get_json("/api/v1/dictionaries/systems", &[], false)
    }

    /// Event-status dictionary (8 items).
    pub fn event_statuses(&mut self) -> ApiResult<Vec<EventStatus>> {
        self.get_json("/api/v1/dictionaries/event-statuses", &[], false)
    }

    /// Location dictionary (paginated).
    pub fn locations(&mut self) -> ApiResult<Vec<Location>> {
        self.get_all_pages(
            "/api/v1/dictionaries/locations",
            PAGE_DICTIONARIES,
            skip_limit,
            false,
        )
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
