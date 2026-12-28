//! Loopback Marionette client for a disposable Firefox smoke-test profile.

use serde_json::{json, Value};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

const PORT_FILE: &str = "MarionetteActivePort";
const MAX_PORT_BYTES: usize = 16;
const MAX_PACKET_BYTES: usize = 64 * 1024;
const MAX_SCRIPT_BYTES: usize = 16 * 1024;
const RETRY_INTERVAL: Duration = Duration::from_millis(100);
const CONNECT_ATTEMPT: Duration = Duration::from_millis(250);
const SCRIPT_TIMEOUT_MS: u64 = 4_000;
const EVALUATE_TIMEOUT: Duration = Duration::from_secs(5);

pub struct Client {
    transport: TimedStream,
    next_id: u32,
}

impl Client {
    /// Open a fresh session in the supplied disposable profile before `deadline`.
    pub fn connect(profile: &Path, deadline: Instant) -> Result<Self, String> {
        let canonical_profile = fs::canonicalize(profile)
            .map_err(|_| "The Firefox smoke-test profile is unavailable")?;
        let port_path = canonical_profile.join(PORT_FILE);
        let stream = loop {
            let remaining = remaining_time(deadline)
                .map_err(|_| "Marionette did not become available before the startup deadline")?;
            if let Some(port) = discover_port(&port_path)? {
                let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
                if let Ok(stream) =
                    TcpStream::connect_timeout(&address, remaining.min(CONNECT_ATTEMPT))
                {
                    break stream;
                }
            }
            thread::sleep(
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(RETRY_INTERVAL),
            );
        };

        let mut client = Self {
            transport: TimedStream { stream, deadline },
            next_id: 1,
        };
        let greeting = read_packet(&mut client.transport)?;
        if greeting["applicationType"].as_str() != Some("gecko")
            || greeting["marionetteProtocol"].as_u64() != Some(3)
        {
            return Err("The loopback listener did not identify as Marionette v3".into());
        }

        let response = client.exchange(
            "WebDriver:NewSession",
            json!({"timeouts": {"script": SCRIPT_TIMEOUT_MS}}),
        )?;
        let Response::Success(session) = response else {
            return Err("Firefox could not start a Marionette session".into());
        };
        verify_session(&session, profile, &canonical_profile)?;
        Ok(client)
    }

    /// Evaluate a trusted smoke-test script in the selected content document.
    pub fn evaluate(&mut self, script: &str, deadline: Instant) -> Result<Value, String> {
        if script.len() > MAX_SCRIPT_BYTES {
            return Err("The Marionette probe script exceeds its size limit".into());
        }
        self.transport.deadline = deadline.min(Instant::now() + EVALUATE_TIMEOUT);
        match self.exchange(
            "WebDriver:ExecuteScript",
            json!({"script": script, "args": [], "sandbox": "webrust2", "newSandbox": false}),
        )? {
            Response::Success(mut result) => result
                .as_object_mut()
                .and_then(|result| result.remove("value"))
                .ok_or_else(|| "Marionette returned a script result without a value".into()),
            Response::Error(error) if navigation_interrupted(&error) => Ok(Value::Null),
            Response::Error(_) => {
                Err("Firefox could not evaluate the Marionette probe script".into())
            }
        }
    }

    fn exchange(&mut self, command: &str, args: Value) -> Result<Response, &'static str> {
        let id = self.next_id;
        self.next_id = id
            .checked_add(1)
            .ok_or("Marionette command IDs exhausted")?;
        let body = serde_json::to_vec(&json!([0, id, command, args]))
            .map_err(|_| "Could not encode a Marionette command")?;
        if body.len() > MAX_PACKET_BYTES {
            return Err("The Marionette command exceeds its packet size limit");
        }
        let mut packet = format!("{}:", body.len()).into_bytes();
        packet.extend_from_slice(&body);
        let response = self
            .transport
            .write_all(&packet)
            .map_err(transport_error)
            .and_then(|()| read_packet(&mut self.transport))
            .and_then(|packet| parse_response(packet, id));
        if response.is_err() {
            // A partial frame cannot be reused. Firefox closes the session with the socket.
            let _ = self.transport.stream.shutdown(Shutdown::Both);
        }
        response
    }
}

fn discover_port(path: &Path) -> Result<Option<u16>, &'static str> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => (),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        _ => return Err("Marionette port discovery requires a regular file"),
    }
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("The Marionette port file is unreadable"),
    };
    let mut bytes = Vec::with_capacity(MAX_PORT_BYTES + 1);
    file.take((MAX_PORT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "The Marionette port file is unreadable")?;
    parse_port(&bytes)
}

fn parse_port(bytes: &[u8]) -> Result<Option<u16>, &'static str> {
    const INVALID: &str = "The Marionette port file is malformed";
    if bytes.len() > MAX_PORT_BYTES {
        return Err(INVALID);
    }
    let port = std::str::from_utf8(bytes)
        .map_err(|_| INVALID)?
        .trim_ascii();
    if port.is_empty() {
        return Ok(None);
    }
    if !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(INVALID);
    }
    port.parse::<u16>()
        .ok()
        .filter(|port| *port > 0)
        .map(Some)
        .ok_or(INVALID)
}

fn verify_session(
    session: &Value,
    profile: &Path,
    canonical_profile: &Path,
) -> Result<(), &'static str> {
    if session["sessionId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .is_none()
        || session["capabilities"]["browserName"].as_str() != Some("firefox")
    {
        return Err("Marionette did not return a Firefox session");
    }
    let reported = session["capabilities"]["moz:profile"]
        .as_str()
        .ok_or("The Marionette session did not identify its profile")?;
    let reported = Path::new(without_verbatim_prefix(reported));
    let matches = [profile, canonical_profile].iter().any(|expected| {
        expected
            .to_str()
            .is_some_and(|expected| Path::new(without_verbatim_prefix(expected)) == reported)
    });
    if !matches {
        return Err("The Marionette session uses a different Firefox profile");
    }
    Ok(())
}

fn without_verbatim_prefix(path: &str) -> &str {
    if cfg!(windows) {
        return path.strip_prefix(r"\\?\").unwrap_or(path);
    }
    path
}

fn read_packet(reader: &mut impl Read) -> Result<Value, &'static str> {
    let mut length = 0;
    loop {
        let mut byte = [0];
        reader.read_exact(&mut byte).map_err(transport_error)?;
        match byte[0] {
            b':' if length != 0 => break,
            b'0'..=b'9' if length != 0 || byte[0] != b'0' => {
                length = length * 10 + usize::from(byte[0] - b'0');
                if length > MAX_PACKET_BYTES {
                    return Err("The Marionette packet exceeds its size limit");
                }
            }
            _ => return Err("The Marionette packet has an invalid length prefix"),
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).map_err(transport_error)?;
    serde_json::from_slice(&body).map_err(|_| "The Marionette packet is not valid JSON")
}

enum Response {
    Success(Value),
    Error(Value),
}

fn parse_response(packet: Value, expected_id: u32) -> Result<Response, &'static str> {
    const INVALID: &str = "Marionette returned an unexpected response";
    let [kind, id, error, result]: [Value; 4] =
        serde_json::from_value(packet).map_err(|_| INVALID)?;
    if kind.as_u64() != Some(1) || id.as_u64() != Some(u64::from(expected_id)) {
        return Err(INVALID);
    }
    if error.is_null() {
        return Ok(Response::Success(result));
    }
    if result.is_null() && error["error"].is_string() {
        return Ok(Response::Error(error));
    }
    Err(INVALID)
}

fn navigation_interrupted(error: &Value) -> bool {
    match error["error"].as_str() {
        Some("no such window") => true,
        Some("javascript error") => error["message"]
            .as_str()
            .is_some_and(|message| message.starts_with("Script evaluation aborted:")),
        _ => false,
    }
}

fn remaining_time(deadline: Instant) -> io::Result<Duration> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(remaining)
}

fn transport_error(error: io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "Marionette communication timed out",
        _ => "The Marionette connection closed or became unreadable",
    }
}

struct TimedStream {
    stream: TcpStream,
    deadline: Instant,
}

impl Read for TimedStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.stream
            .set_read_timeout(Some(remaining_time(self.deadline)?))?;
        self.stream.read(buffer)
    }
}

impl Write for TimedStream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.stream
            .set_write_timeout(Some(remaining_time(self.deadline)?))?;
        self.stream.write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_bounded_numeric_ports() {
        assert_eq!(parse_port(b"53142\r\n"), Ok(Some(53142)));
        assert_eq!(parse_port(b""), Ok(None));
        for invalid in [
            "0",
            "65536",
            "+42",
            "127.0.0.1:42",
            "42\n43",
            "00000000000000042",
        ] {
            assert!(parse_port(invalid.as_bytes()).is_err(), "{invalid}");
        }
    }

    #[test]
    fn reads_packets_by_byte_length() {
        let mut frames = "4:\"é\"2:[]".as_bytes();
        assert_eq!(read_packet(&mut frames), Ok(json!("é")));
        assert_eq!(read_packet(&mut frames), Ok(json!([])));
    }

    #[test]
    fn rejects_malformed_oversized_and_truncated_packets() {
        for invalid in ["0:", "00000001:0", "x:{}", "999999:", "3:{}", "2:{{"] {
            assert!(read_packet(&mut invalid.as_bytes()).is_err(), "{invalid}");
        }
    }

    #[test]
    fn rejects_mismatched_responses_and_accepts_navigation_interruptions() {
        assert!(parse_response(json!([1, 2, null, {"value": 42}]), 1).is_err());
        assert!(parse_response(json!([0, 1, null, {"value": 42}]), 1).is_err());
        assert!(parse_response(json!([1, 1, null, {"value": 42}, null]), 1).is_err());
        let response = parse_response(
            json!([1, 1, {"error": "javascript error", "message": "Script evaluation aborted: actor destroyed"}, null]),
            1,
        ).unwrap();
        assert!(matches!(response, Response::Error(error) if navigation_interrupted(&error)));
        assert!(!navigation_interrupted(
            &json!({"error": "javascript error", "message": "SyntaxError"})
        ));
    }

    #[test]
    fn requires_the_expected_firefox_profile() {
        let profile = Path::new("smoke-profile");
        let mut session = json!({
            "sessionId": "test-session",
            "capabilities": {"browserName": "firefox", "moz:profile": "smoke-profile"},
        });
        assert_eq!(verify_session(&session, profile, profile), Ok(()));
        session["capabilities"]["moz:profile"] = json!("another-profile");
        assert!(verify_session(&session, profile, profile).is_err());
    }
}
