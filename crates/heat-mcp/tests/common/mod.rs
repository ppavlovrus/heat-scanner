//! Shared bits of the integration tests: the client side of the protocol
//! and temp dirs. Not a test target itself.

use std::path::PathBuf;

use rmcp::ClientHandler;

/// The MCP client for tests: it answers none of the server's requests
/// (a server never sends any in this protocol subset).
#[derive(Debug, Default, Clone)]
pub(crate) struct DummyClient;

impl ClientHandler for DummyClient {}

/// A fresh temp directory path, unique per test name. Not created: the
/// store must cope with a missing root.
pub(crate) fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("heat-mcp-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}
