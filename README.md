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

## Layout

A Cargo workspace: `crates/heat-core` is the library (wire models, the
polite HTTP client, configuration, storage) and `crates/heat-cli` is the
`heat-scanner` binary, a thin layer over the core.

## Politeness

One request at a time, >=400 ms apart, 30 s timeout, up to 3 attempts on
server/network errors, one token refresh per 401, honest User-Agent.
Never parallel — by design.

## Development

```sh
just check         # fmt + clippy -D warnings + offline tests
just harness-test  # enforcement layer self-tests
```

Tests run against captured fixtures in `crates/heat-core/tests/fixtures/`
— no network needed.
