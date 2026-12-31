//! Offline test doubles for HEAT: a local TCP listener that serves one
//! canned response per connection and records every raw request, plus a
//! loader for the captured fixtures. Built only with the `test-support`
//! feature, so a release build carries none of it. `std::net` only, no
//! new dependencies.
//!
//! Responses are served in order: the n-th connection gets the n-th
//! canned response, and every response closes the connection, so one
//! connection carries exactly one request. Once the canned list is
//! exhausted the listener is gone and further connections are refused.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");

/// A running mock: its base URL and the raw requests received so far.
#[derive(Debug)]
pub struct MockServer {
    base: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl MockServer {
    /// Base URL for `HeatClient::new`: `http://127.0.0.1:<port>`.
    pub fn base(&self) -> &str {
        &self.base
    }

    /// Every request so far in arrival order: headers and body as raw
    /// text (so tests can look for a path, a bearer token or a header).
    ///
    /// # Panics
    ///
    /// When the request log's mutex is poisoned (a recording thread
    /// panicked while holding it — a bug in the mock, not in the code
    /// under test).
    pub fn requests(&self) -> Vec<String> {
        self.requests.lock().expect("requests mutex").clone()
    }
}

/// A canned response: `status_line` as in `404 Not Found`, a JSON
/// content type and `body`.
pub fn response(status_line: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// A canned `200 OK` with `body`.
pub fn ok(body: &str) -> String {
    response("200 OK", body)
}

/// A canned token response carrying `access` and `refresh`.
pub fn tokens(access: &str, refresh: &str) -> String {
    ok(&format!(
        "{{\"access_token\":\"{access}\",\"refresh_token\":\"{refresh}\"}}"
    ))
}

/// A captured live response from `tests/fixtures/`.
///
/// # Panics
///
/// When the fixture is missing: a committed fixture is a precondition.
pub fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{FIXTURES}{name}")).expect("fixture is committed")
}

/// Start a mock that answers with `responses` in order, one per
/// connection, on an ephemeral local port. The serving thread exits after
/// the last response.
///
/// # Panics
///
/// When no local port can be bound.
pub fn mock_server(responses: Vec<String>) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral local port");
    let port = listener
        .local_addr()
        .expect("read the local address")
        .port();
    let requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&requests);
    std::thread::spawn(move || {
        for canned in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let raw = read_request(&mut stream);
            recorded.lock().expect("requests mutex").push(raw);
            let _ = stream.write_all(canned.as_bytes());
            let _ = stream.flush();
        }
    });
    MockServer {
        base: format!("http://127.0.0.1:{port}"),
        requests,
    }
}

/// Where the request headers end (index just past the blank line).
fn header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|position| position + 4)
}

fn content_length(headers: &[u8]) -> usize {
    let text = String::from_utf8_lossy(headers).to_ascii_lowercase();
    text.lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(0)
}

/// One raw request (headers + body), read until complete.
fn read_request(stream: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 256];
    loop {
        if let Some(end) = header_end(&buf)
            && buf.len() - end >= content_length(&buf[..end])
        {
            return String::from_utf8_lossy(&buf).into_owned();
        }
        let read = stream.read(&mut chunk).unwrap_or(0);
        if read == 0 {
            return String::from_utf8_lossy(&buf).into_owned();
        }
        buf.extend_from_slice(&chunk[..read]);
    }
}
