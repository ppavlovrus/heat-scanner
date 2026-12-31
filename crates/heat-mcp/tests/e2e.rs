//! The real binary over real stdio, under the real rmcp client — the
//! transport a hub uses.

mod common;

use std::process::Command as StdCommand;
use std::time::Duration;

use common::{DummyClient, temp_dir};
use heat_core::testing::{fixture, mock_server, ok};
use heat_mcp::dto::ListEventsOutput;
use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use rmcp::transport::TokioChildProcess;
use serde_json::{Value, json};

/// The binary with every HEAT_* setting of the developer's environment
/// removed: a test must never reach the real site, let alone with real
/// credentials.
fn command() -> StdCommand {
    let mut command = StdCommand::new(env!("CARGO_BIN_EXE_heat-mcp"));
    for key in [
        "HEAT_BASE_URL",
        "HEAT_DATA_DIR",
        "HEAT_EMAIL",
        "HEAT_PASSWORD",
        "HEAT_PASSWORD_FILE",
    ] {
        command.env_remove(key);
    }
    command
}

/// A captured fixture served as a `200 OK` response.
fn fixture_ok(name: &str) -> String {
    ok(&fixture(name))
}

fn arguments(value: &Value) -> serde_json::Map<String, Value> {
    value.as_object().expect("object arguments").clone()
}

#[tokio::test]
async fn the_binary_serves_three_tools_over_stdio() {
    let mock = mock_server(vec![
        fixture_ok("dictionaries_cities.json"),
        fixture_ok("dictionaries_systems.json"),
        fixture_ok("events.json"),
        fixture_ok("dictionaries_locations.json"),
        fixture_ok("dictionaries_event_statuses.json"),
    ]);
    let mut child = tokio::process::Command::from(command());
    child.env("HEAT_BASE_URL", mock.base());
    child.env("HEAT_DATA_DIR", temp_dir("e2e"));
    let client = DummyClient
        .serve(TokioChildProcess::new(child).expect("the binary starts"))
        .await
        .expect("initialize over stdio");

    let tools = client.list_tools(None).await.expect("tools/list");
    let mut names: Vec<String> = tools
        .tools
        .iter()
        .map(|tool| tool.name.to_string())
        .collect();
    names.sort();
    assert_eq!(names, ["export_rosters", "get_event", "list_events"]);
    assert!(
        tools.tools.iter().all(|tool| tool.output_schema.is_some()),
        "every tool declares structured output"
    );

    let result = client
        .call_tool(
            CallToolRequestParams::new("list_events".to_owned())
                .with_arguments(arguments(&json!({"days": 7}))),
        )
        .await
        .expect("tools/call list_events");
    assert_eq!(result.is_error, Some(false), "{:?}", result.content);
    let out: ListEventsOutput = result.into_typed().expect("structured content");
    assert_eq!(out.days, 7);
    assert_eq!(out.events.len(), 6);
    assert_eq!(mock.requests().len(), 5, "dictionaries, events, names");

    tokio::time::timeout(Duration::from_secs(5), client.cancel())
        .await
        .expect("the binary ends the session")
        .expect("cancel");
}

#[test]
fn the_server_refuses_a_relative_data_dir_and_keeps_stdout_clean() {
    for (label, data_dir) in [("unset", None), ("relative", Some("data"))] {
        let mut command = command();
        if let Some(dir) = data_dir {
            command.env("HEAT_DATA_DIR", dir);
        }
        let output = command.output().expect("the binary runs");

        assert_eq!(output.status.code(), Some(1), "{label}: exit code");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("HEAT_DATA_DIR must be an absolute path"),
            "{label}: stderr was\n{stderr}"
        );
        assert!(
            output.stdout.is_empty(),
            "{label}: stdout is the protocol, nothing else"
        );
    }
}
