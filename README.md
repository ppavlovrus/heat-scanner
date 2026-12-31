# heat-scanner

A polite CLI scanner for [heat-online.ru](https://heat-online.ru) — the
Russian tournament platform for Warhammer 40,000 and other systems
(HEAT = Hyper Elo and Tournaments).

The scanner talks to the site's REST API (FastAPI, OpenAPI spec at
`/api/openapi.json`) — no HTML scraping — and stores what it finds as
local files under `data/`.

| Command | Auth | What it does |
|---|---|---|
| `upcoming` | no | events in a city within the next N days |
| `scan` | yes | finished tournaments from the last N days: event records, registrations, roster exports |
| `event <ID>` | yes | one tournament in depth: record, registrations, roster |

## Setup

```sh
just setup   # .env from .env.example, git hooks
$EDITOR .env # HEAT_EMAIL / HEAT_PASSWORD
```

## Usage

```sh
just run upcoming --city Москва --days 30 --system wh40k
just run scan --city Москва --days 30 --system wh40k
just run event 518
```

Output layout (gitignored):

```
data/events.json               # every event ever seen, merged by event_id
data/registrations/<id>.json   # who played: members, factions, elo
data/rosters/<id>.xlsx         # army lists exported from the site
```

## heat-mcp: the same data for AI agents

`heat-mcp` is an MCP server over stdio with three tools: `list_events`
(public: upcoming or past tournaments in a city), `get_event` (one
tournament with its registrations) and `export_rosters` (downloads roster
exports into the same `data/rosters/` the CLI uses). Build it with
`cargo build -p heat-mcp --release` and register it with your MCP hub —
the config carries paths, never the password:

```json
{
  "mcp": {
    "servers": {
      "heat": {
        "type": "stdio",
        "command": "/abs/path/to/target/release/heat-mcp",
        "env": {
          "HEAT_DATA_DIR": "/abs/path/to/heat-scanner/data",
          "HEAT_EMAIL": "you@example.com",
          "HEAT_PASSWORD_FILE": "/Users/you/heat_password"
        }
      }
    }
  }
}
```

- `HEAT_DATA_DIR` must be absolute: the hub launches the server with its
  own working directory. The server exits with code 1 otherwise.
- Credentials are optional. `list_events` works without them; the two
  other tools answer with an error that says what to set. `HEAT_PASSWORD`
  works too when the hub can pass secrets as env.
- Logs go to stderr; stdout is the protocol. Every tool error is a tool
  result (`isError`), the server survives HEAT outages.

## Layout

A Cargo workspace: `crates/heat-core` is the library (wire models, the
polite HTTP client, configuration, storage), `crates/heat-cli` is the
`heat-scanner` binary and `crates/heat-mcp` the MCP server — both thin
front-ends over the core.

## Politeness

One request at a time, >=400 ms apart, 30 s timeout, up to 3 attempts on
server/network errors, and on a 401 one session recovery (a token refresh,
then — only with stored credentials — one fresh login), honest User-Agent.
Never parallel — by design. The MCP server shares the rule: every tool
call goes through the one client, so parallel calls are serialized.

## Development

```sh
just check         # fmt + clippy -D warnings + offline tests
just harness-test  # enforcement layer self-tests
```

Tests run against captured fixtures in `crates/heat-core/tests/fixtures/`
— no network needed.
