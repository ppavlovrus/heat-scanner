//! Tool-level failures: everything a tool reports about its own work.
//! Every one of them becomes a tool error — `isError` with a message the
//! agent can act on — never a panic: the server outlives any HEAT
//! failure. Arguments rmcp itself cannot deserialize (a wrong type) never
//! reach the tool: rmcp answers them itself, as a tool error reading
//! `failed to deserialize parameters: …`.

use rmcp::handler::server::tool::IntoCallToolResult;
use rmcp::model::{CallToolResponse, CallToolResult, ContentBlock};

use heat_core::api::ApiError;

/// Why a tool call failed. `Debug` is safe: the password never reaches
/// it (the core's own `Debug` implementations redact it).
#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    /// A HEAT request failed after the client's own retries.
    #[error(transparent)]
    Heat(#[from] ApiError),
    /// The blocking task running a HEAT call or a store write panicked
    /// or was cancelled.
    #[error("the call did not finish: {0}")]
    Join(#[from] tokio::task::JoinError),
    /// A roster could not be written under `HEAT_DATA_DIR`.
    #[error(transparent)]
    Store(#[from] anyhow::Error),
    /// The arguments are outside the tool's contract.
    #[error("invalid arguments: {0}")]
    Invalid(String),
}

impl ToolError {
    /// The text the agent sees: what went wrong and, where it helps,
    /// what to do about it.
    pub fn message(&self) -> String {
        match self {
            Self::Heat(ApiError::NoCredentials) => {
                "the server has no HEAT credentials: set HEAT_EMAIL and HEAT_PASSWORD (or \
                 HEAT_PASSWORD_FILE) in its environment and restart it; list_events works \
                 without them"
                    .to_owned()
            }
            Self::Heat(ApiError::Http {
                status: 429, path, ..
            }) => format!(
                "HEAT kept answering 429 to {path} after retries: it is rate-limiting this \
                 server, so wait before calling again rather than retrying at once"
            ),
            Self::Heat(error @ (ApiError::Auth { .. } | ApiError::Unauthorized)) => {
                format!(
                    "{error}; check HEAT_EMAIL and the password it is read from (HEAT_PASSWORD or \
                     HEAT_PASSWORD_FILE)"
                )
            }
            _ => self.to_string(),
        }
    }
}

impl IntoCallToolResult for ToolError {
    fn into_call_tool_result(self) -> Result<CallToolResponse, rmcp::ErrorData> {
        Ok(CallToolResult::error(vec![ContentBlock::text(self.message())]).into())
    }
}

/// Log a failed tool call once, at the tool boundary: the agent gets
/// `message`, the operator gets the full error in the server log (stderr).
pub(crate) fn failed(tool: &str, error: &ToolError) {
    tracing::warn!(tool, error = %error, "tool call failed");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_hints_at_credentials_for_auth_failures() {
        let error = ToolError::Heat(ApiError::NoCredentials);
        assert!(
            error.message().contains("HEAT_PASSWORD_FILE"),
            "{}",
            error.message()
        );
        assert!(
            error.message().contains("list_events"),
            "{}",
            error.message()
        );

        let error = ToolError::Heat(ApiError::Auth {
            status: 401,
            what: "logging in",
        });
        let message = error.message();
        assert!(
            message.starts_with("auth failed (HTTP 401) while logging in"),
            "{message}"
        );
        assert!(
            message.ends_with(
                "check HEAT_EMAIL and the password it is read from (HEAT_PASSWORD or \
                 HEAT_PASSWORD_FILE)"
            ),
            "{message}"
        );
    }

    #[test]
    fn message_tells_the_agent_to_back_off_when_heat_throttles() {
        // The server aborts the export on a 429; the text must not send
        // the agent straight back into a service that said "slow down".
        let error = ToolError::Heat(ApiError::Http {
            status: 429,
            path: "/api/v1/events/1".to_owned(),
            body: String::new(),
        });
        let message = error.message();
        assert!(message.contains("429"), "{message}");
        assert!(message.contains("/api/v1/events/1"), "{message}");
        assert!(message.contains("rate-limiting"), "{message}");
        assert!(
            message.ends_with("rather than retrying at once"),
            "{message}"
        );
    }

    #[test]
    fn message_is_the_display_for_everything_else() {
        let error = ToolError::Heat(ApiError::Http {
            status: 502,
            path: "/api/v1/events/1".to_owned(),
            body: "{}".to_owned(),
        });
        assert_eq!(error.message(), error.to_string());
        assert!(error.message().contains("502"), "{}", error.message());

        let error = ToolError::Invalid("days must be 1..=366, got 400".to_owned());
        assert_eq!(
            error.message(),
            "invalid arguments: days must be 1..=366, got 400"
        );
    }
}
