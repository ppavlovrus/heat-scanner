# AGENTS.md — heat-scanner contract

A Cargo workspace that harvests tournament data from
[heat-online.ru](https://heat-online.ru) (HEAT = Hyper Elo and Tournaments)
through its public REST API — no HTML scraping. `heat-core` is the client
library; `heat-cli` is the `heat-scanner` binary with three commands:
`upcoming` (public events window), `scan` (incremental harvest of finished
tournaments), `event <id>` (one tournament in depth); `heat-mcp` is an
MCP server over stdio with three tools for AI agents (`list_events`,
`get_event`, `export_rosters`).

## Map

| Path | Role |
|---|---|
| `crates/heat-core/src/config.rs` | env + optional `.env`; credentials come only from the environment or `HEAT_PASSWORD_FILE` |
| `crates/heat-core/src/models.rs` | wire models; unknown fields survive in `extra` via `#[serde(flatten)]`, so stored JSON is lossless |
| `crates/heat-core/src/api.rs` | the only HTTP module — sequential, throttled, retrying (see below); dictionary lookups by name |
| `crates/heat-core/src/dates.rs` | RFC 3339 timestamps: MSK display format, wire filters |
| `crates/heat-core/src/store.rs` | `data/` output: `events.json` merged by id, per-event files, atomic writes |
| `crates/heat-core/src/testing.rs` | mock HEAT server + fixture loader, `test-support` feature only |
| `crates/heat-cli/src/main.rs` | CLI surface (clap derive) and dispatch |
| `crates/heat-cli/src/commands.rs` | subcommand implementations and printing |
| `crates/heat-mcp/src/server.rs` | the three tools; every core call goes through `HeatMcp::heat` |
| `crates/heat-mcp/src/dto.rs` | tool arguments and result projections (never the lossless models) |
| `crates/heat-mcp/src/error.rs` | `ToolError` → tool error (`isError`), never a panic or a protocol error |
| `crates/heat-mcp/src/main.rs` | wiring only; builds the HEAT client *before* the tokio runtime starts |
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
`.env.example` documents the keys), or `HEAT_PASSWORD_FILE` — a file
holding the password, read only when `HEAT_PASSWORD` is absent (an MCP
hub config carries a path, not the secret). Never in the repo, never
logged, never printed. Tokens live in memory only.

## The MCP server

- **stdout is the protocol.** Nothing in `heat-mcp` prints; logs go to
  stderr through `tracing`. clippy's `print_stdout` is on workspace-wide.
- Every core call goes through `HeatMcp::heat` (the client lock taken
  and released inside the blocking pool) and every disk operation through
  `on_disk`: the politeness contract holds under parallel tool calls.
- `reqwest`'s blocking client must not be *built* inside an async
  runtime — `main.rs` builds it before `Runtime::new()`; tests build it
  via `spawn_blocking`.
- Whatever fails inside a tool (HEAT, disk, arguments outside the
  contract) is a tool error (`isError` with a hint), never a panic; a 4xx
  other than 429 about one event is one row of `export_rosters`,
  anything systemic (5xx, 429, network, credentials) aborts the call.
  Arguments rmcp itself cannot deserialize (a wrong type) never reach the
  tool: rmcp answers them itself, as a tool error reading `failed to
  deserialize parameters: …` — not as a protocol error.
- Annotations are honest: `list_events`/`get_event` are read-only;
  `export_rosters` writes files (`readOnlyHint: false`,
  `destructiveHint: false`, idempotent). Write operations on HEAT itself
  need an explicit decision first.

## Hard layer

Copied from the service template of `agentic_development_base`: the agent
gate (`.zcode/`, `.claude/`, `.codex/`), the git hook `.githooks/commit-msg`,
and CI. Conventional Commits, single `-m`; no `--no-verify`, no direct
pushes to `main`. `just hooks` wires the hook up; `just harness-test`
self-tests it. Upstream harness updates are re-copied wholesale.

## Conventions

- Workspace boundary: `heat-core` returns data and logs through `tracing`;
  printing lives in `heat-cli` only — it is the CLI edge; `heat-mcp` prints
  nothing at all.
- Errors: typed `ApiError` (thiserror) in `api.rs`; `anyhow` above it.
- Offline tests of anything HTTP go through `heat_core::testing` (mock
  server, fixtures) — enabled by the `test-support` feature, never on in
  a release build. `heat-mcp` tests drive the tools over an in-memory
  transport and, end to end, the real binary over stdio.
- Wire time is RFC 3339 strings; parsed only for display (MSK, UTC+3).
- `scan` is incremental (existing per-event files are skipped); `event`
  re-fetches its single event.
- Comments in English; commit messages follow the hard layer above.
