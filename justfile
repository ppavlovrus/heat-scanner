# Canonical tasks. `just` with no arguments lists them all.
default:
    @just --list

# One-time bootstrap: .env from the example, git hooks
setup:
    @[ -f .env ] || cp .env.example .env
    @just hooks

# Point git at the checked-in hooks (commit message validation)
hooks:
    chmod +x .githooks/commit-msg
    git config core.hooksPath .githooks

# Enforcement harness self-tests (commit rules, content rules, gate)
harness-test:
    @./tools/harness/gate --selftest

# Quality gate: formatting + lints + tests across every crate. Run before
# every commit. `--all-features` keeps feature-gated code compiled.
check:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets --all-features -- -D warnings
    cargo test --workspace --all-features

# Tests only (offline: fixtures + temp dirs, no network)
test:
    cargo test --workspace --all-features

lint:
    cargo clippy --workspace --all-targets --all-features -- -D warnings

fmt:
    cargo fmt --all

# Run a CLI command, e.g. `just run upcoming --city Москва`
run *args:
    cargo run -p heat-cli -- {{args}}

# Run the MCP server over stdio (an MCP hub normally launches it)
run-mcp *args:
    cargo run -p heat-mcp -- {{args}}
