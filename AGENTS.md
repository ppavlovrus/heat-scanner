# AGENTS.md — heat-scanner contract

A Cargo workspace that harvests tournament data from
[heat-online.ru](https://heat-online.ru) (HEAT = Hyper Elo and Tournaments)
through its public REST API — no HTML scraping. `heat-core` is the client
library; `heat-cli` is the `heat-scanner` binary with three commands:
`upcoming` (public events window), `scan` (incremental harvest of finished
tournaments), `event <id>` (one tournament in depth).

## Map

| Path | Role |
|---|---|
| `crates/heat-core/src/config.rs` | env + optional `.env`; credentials come only from the environment |
| `crates/heat-core/src/models.rs` | wire models; unknown fields survive in `extra` via `#[serde(flatten)]`, so stored JSON is lossless |
| `crates/heat-core/src/api.rs` | the only HTTP module — sequential, throttled, retrying (see below); dictionary lookups by name |
| `crates/heat-core/src/dates.rs` | RFC 3339 timestamps: MSK display format, wire filters |
| `crates/heat-core/src/store.rs` | `data/` output: `events.json` merged by id, per-event files, atomic writes |
| `crates/heat-core/src/testing.rs` | mock HEAT server + fixture loader, `test-support` feature only |
| `crates/heat-cli/src/main.rs` | CLI surface (clap derive) and dispatch |
| `crates/heat-cli/src/commands.rs` | subcommand implementations and printing |
| `crates/heat-core/tests/fixtures/` | captured live API responses (no token material, no credentials) |
| `tools/harness/` | hard layer copied from `agentic_development_base` — do not diverge locally |

## The politeness contract (the main invariant)

HEAT is a small community service, not a quota'd data source. The scanner
is fully sequential by design: one request at a time, >=400 ms apart, a
meaningful User-Agent. Never add concurrency, batch endpoints or a
smaller throttle without discussing it first. Retries only on
5xx/429/network errors with a 1 s / 2 s backoff; 4xx is never retried
(except the single session recovery on 401: one refresh, and — only when
the client keeps credentials — one fresh login). Login and refresh
themselves are single-shot: failing auth is loud, not retried. The CLI
stores no credentials in its client and logs in explicitly, exactly once
per run; only a long-lived front-end (a server) passes credentials and
gets the lazy login and the re-login.

## Cycle before "done"

`just check` = fmt + clippy `-D warnings` + tests. Tests are offline:
fixtures and temp dirs, no network. For API-touching changes the acceptance
check is a live smoke: `just run upcoming`, then `scan` / `event` with real
credentials.

## Credentials

`HEAT_EMAIL` / `HEAT_PASSWORD` via env or `.env` (gitignored;
`.env.example` documents the keys). Never in the repo, never logged, never
printed. Tokens live in memory for one run only.

## Hard layer

Copied from the service template of `agentic_development_base`: the agent
gate (`.zcode/`, `.claude/`, `.codex/`), the git hook `.githooks/commit-msg`,
and CI. Conventional Commits, single `-m`; no `--no-verify`, no direct
pushes to `main`. `just hooks` wires the hook up; `just harness-test`
self-tests it. Upstream harness updates are re-copied wholesale.

## Conventions

- Workspace boundary: `heat-core` returns data and logs through `tracing`;
  printing lives in `heat-cli` only — it is the CLI edge.
- Errors: typed `ApiError` (thiserror) in `api.rs`; `anyhow` above it.
- Offline tests of anything HTTP go through `heat_core::testing` (mock
  server, fixtures) — enabled by the `test-support` feature, never on in
  a release build.
- Wire time is RFC 3339 strings; parsed only for display (MSK, UTC+3).
- `scan` is incremental (existing per-event files are skipped); `event`
  re-fetches its single event.
- Comments in English; commit messages follow the hard layer above.
