//! Hosts the Twitch iframe under a loopback origin supported by the provider.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use url::Url;

const HOST: &str = "127.0.0.1";
const PAGE_PATH: &str = "/twitch";
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_CONNECTIONS: usize = 8;
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(2);
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(50);

const BAD_REQUEST: &[u8] =
    b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";
const NOT_FOUND: &[u8] =
    b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";
const METHOD_NOT_ALLOWED: &[u8] = b"HTTP/1.1 405 Method Not Allowed\r\nAllow: GET\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";
const HEADER_TOO_LARGE: &[u8] = b"HTTP/1.1 431 Request Header Fields Too Large\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";

/// A reloadable local document containing one official Twitch player iframe.
///
/// Dropping the page wakes the HTTP helper and closes its listener and clients.
pub struct TwitchPage {
    url: Url,
    frame_url: Url,
    // Dropping the sender disconnects and wakes the worker without a blocking join.
    _shutdown: Sender<()>,
}

impl TwitchPage {
    pub fn start(player: &super::Player, muted: bool) -> Result<Self, String> {
        let frame_url = twitch_frame_url(player, muted)?;
        let response = page_response(&frame_url);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|error| format!("Could not bind the Twitch loopback listener: {error}"))?;
        listener.set_nonblocking(true).map_err(|error| {
            format!("Could not configure the Twitch loopback listener: {error}")
        })?;
        let address = listener
            .local_addr()
            .map_err(|error| format!("Could not read the Twitch loopback address: {error}"))?;
        let url = Url::parse(&format!("http://{address}{PAGE_PATH}"))
            .map_err(|error| format!("Could not construct the Twitch loopback URL: {error}"))?;
        let (shutdown, stopped) = mpsc::channel();
        drop(
            thread::Builder::new()
                .name("twitch-loopback".into())
                .spawn(move || serve(listener, address.to_string(), &response, stopped))
                .map_err(|error| format!("Could not start the Twitch loopback helper: {error}"))?,
        );
        Ok(Self {
            url,
            frame_url,
            _shutdown: shutdown,
        })
    }

    pub fn url(&self) -> &Url {
        &self.url
    }

    pub fn frame_url(&self) -> &Url {
        &self.frame_url
    }
}

fn twitch_frame_url(player: &super::Player, muted: bool) -> Result<Url, String> {
    let (key, id) = match player.kind {
        "twitch" => ("channel", player.id.as_str().to_owned()),
        "vod" => ("video", format!("v{}", player.id)),
        _ => return Err("The loopback player requires a Twitch channel or video".into()),
    };
    let mut url = Url::parse("https://player.twitch.tv/").expect("valid Twitch player URL");
    url.query_pairs_mut()
        .append_pair(key, &id)
        .append_pair("parent", HOST)
        .append_pair("autoplay", "true")
        .append_pair("muted", if muted { "true" } else { "false" });
    Ok(url)
}

fn escape_html_attribute(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

fn page_response(frame_url: &Url) -> String {
    let src = escape_html_attribute(frame_url.as_str());
    let document = format!(
        r#"<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Twitch player</title>
<style>html,body{{height:100%;margin:0;background:#000}}iframe{{display:block;border:0;width:100%;height:100%;min-width:400px;min-height:300px}}</style>
<iframe id="twitch-player" name="twitch-player" title="Twitch player" src="{src}" allow="autoplay; fullscreen; picture-in-picture; encrypted-media" allowfullscreen></iframe>
</html>"#
    );
    format!(
        "HTTP/1.1 200 OK\r\n\
         Connection: close\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\n\
         X-Frame-Options: DENY\r\n\
         Referrer-Policy: strict-origin-when-cross-origin\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; frame-src https://player.twitch.tv; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\r\n\
         Content-Length: {}\r\n\r\n{document}",
        document.len()
    )
}

fn serve(listener: TcpListener, authority: String, page: &str, stopped: Receiver<()>) {
    let mut connections: Vec<Connection<'_>> = Vec::with_capacity(MAX_CONNECTIONS);
    loop {
        for _ in connections.len()..MAX_CONNECTIONS {
            let Ok((stream, _)) = listener.accept() else {
                break;
            };
            if stream.set_nonblocking(true).is_ok() {
                connections.push(Connection {
                    stream,
                    deadline: Instant::now() + CONNECTION_TIMEOUT,
                    headers: Vec::new(),
                    response: None,
                    written: 0,
                });
            }
        }
        connections.retain_mut(|connection| connection.advance(&authority, page.as_bytes()));
        let poll_interval = if connections.is_empty() {
            IDLE_POLL_INTERVAL
        } else {
            POLL_INTERVAL
        };
        if stopped.recv_timeout(poll_interval) != Err(mpsc::RecvTimeoutError::Timeout) {
            return;
        }
    }
}

struct Connection<'a> {
    stream: TcpStream,
    deadline: Instant,
    headers: Vec<u8>,
    response: Option<&'a [u8]>,
    written: usize,
}

impl<'a> Connection<'a> {
    fn advance(&mut self, authority: &str, page: &'a [u8]) -> bool {
        if Instant::now() >= self.deadline {
            return false;
        }
        if self.response.is_none() {
            let previous_len = self.headers.len();
            let mut chunk = [0; 2048];
            let remaining = (MAX_HEADER_BYTES - previous_len).min(chunk.len());
            match self.stream.read(&mut chunk[..remaining]) {
                Ok(0) => return false,
                Ok(read) => self.headers.extend_from_slice(&chunk[..read]),
                Err(error) => return should_retry(&error),
            }

            // Start at the last possible delimiter overlap with the previous read.
            let search_from = previous_len.saturating_sub(3);
            if let Some(end) = self.headers[search_from..]
                .windows(4)
                .position(|bytes| bytes == b"\r\n\r\n")
            {
                self.response = Some(request_response(
                    &self.headers[..search_from + end],
                    authority,
                    page,
                ));
            } else if self.headers.len() == MAX_HEADER_BYTES {
                self.response = Some(HEADER_TOO_LARGE);
            }
        }

        let Some(response) = self.response else {
            return true;
        };
        match self.stream.write(&response[self.written..]) {
            Ok(0) => false,
            Ok(count) => {
                self.written += count;
                self.written < response.len()
            }
            Err(error) => should_retry(&error),
        }
    }
}

fn should_retry(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

fn request_response<'a>(request: &[u8], authority: &str, page: &'a [u8]) -> &'a [u8] {
    match parse_request(request, authority) {
        Some(("GET", PAGE_PATH)) => page,
        Some((_, PAGE_PATH)) => METHOD_NOT_ALLOWED,
        Some(_) => NOT_FOUND,
        None => BAD_REQUEST,
    }
}

fn parse_request<'a>(request: &'a [u8], authority: &str) -> Option<(&'a str, &'a str)> {
    let mut lines = std::str::from_utf8(request).ok()?.split("\r\n");
    let mut request_line = lines.next()?.split(' ');
    let method = request_line.next()?;
    let path = request_line.next()?;
    let version = request_line.next()?;
    if !is_http_token(method)
        || !path.starts_with('/')
        || !path.bytes().all(|byte| byte.is_ascii_graphic())
        || !matches!(version, "HTTP/1.0" | "HTTP/1.1")
        || request_line.next().is_some()
    {
        return None;
    }

    let mut has_host = false;
    let mut has_content_length = false;
    for line in lines {
        let (name, value) = line.split_once(':')?;
        if !is_http_token(name)
            || value
                .bytes()
                .any(|byte| byte.is_ascii_control() && byte != b'\t')
        {
            return None;
        }
        let value = value.trim_matches([' ', '\t']);
        if name.eq_ignore_ascii_case("host") {
            if has_host || value != authority {
                return None;
            }
            has_host = true;
        } else if name.eq_ignore_ascii_case("content-length") {
            if has_content_length || value != "0" {
                return None;
            }
            has_content_length = true;
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            return None;
        }
    }

    has_host.then_some((method, path))
}

fn is_http_token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Player;

    #[test]
    fn canonical_channel_and_video_frames() {
        let channel = Player::parse("https://www.twitch.tv/CritterVision").unwrap();
        let channel_frame = twitch_frame_url(&channel, true).unwrap();
        assert_eq!(
            channel_frame.as_str(),
            "https://player.twitch.tv/?channel=crittervision&parent=127.0.0.1&autoplay=true&muted=true"
        );
        let video = Player::parse("https://www.twitch.tv/videos/123").unwrap();
        assert_eq!(
            twitch_frame_url(&video, false).unwrap().as_str(),
            "https://player.twitch.tv/?video=v123&parent=127.0.0.1&autoplay=true&muted=false"
        );
        let youtube = Player::parse("https://youtu.be/8aGhZQkoFbQ").unwrap();
        assert!(twitch_frame_url(&youtube, false).is_err());
        assert_eq!(escape_html_attribute("<&>\"'"), "&lt;&amp;&gt;&quot;&#39;");
    }

    #[test]
    fn accepts_only_get_on_exact_route_and_authority() {
        let authority = "127.0.0.1:49152";
        let page = b"served page";
        let response = |request: &str| request_response(request.as_bytes(), authority, page);
        assert_eq!(
            response("GET /twitch HTTP/1.1\r\nhOST:\t127.0.0.1:49152"),
            page
        );
        for malformed in [
            "GET /twitch HTTP/1.1",
            "GET /twitch HTTP/1.1\r\nHost: 127.0.0.1",
            "GET /twitch HTTP/1.1\r\nHost: local.example:49152",
            "GET /twitch HTTP/1.1\r\nHost: 127.0.0.1:49152\r\nHost: 127.0.0.1:49152",
            "GET http://127.0.0.1:49152/twitch HTTP/1.1\r\nHost: 127.0.0.1:49152",
            "GET /twitch HTTP/1.1\r\nHost: 127.0.0.1:49152\r\nContent-Length: 1",
            "GET /twitch HTTP/1.1\r\nHost: 127.0.0.1:49152\r\nTransfer-Encoding: chunked",
        ] {
            assert_eq!(response(malformed), BAD_REQUEST, "{malformed}");
        }
        assert_eq!(
            response("GET /twitch?x=y HTTP/1.1\r\nHost: 127.0.0.1:49152"),
            NOT_FOUND
        );
        assert_eq!(
            response("POST /twitch HTTP/1.1\r\nHost: 127.0.0.1:49152"),
            METHOD_NOT_ALLOWED
        );
    }

    #[test]
    fn serves_reload_while_another_connection_waits_and_stops_on_drop() {
        let player = Player::parse("https://www.twitch.tv/CritterVision").unwrap();
        let page = TwitchPage::start(&player, true).unwrap();
        assert_eq!(page.url().host_str(), Some(HOST));
        assert_eq!(page.url().path(), PAGE_PATH);
        let port = page.url().port().unwrap();
        let address = (Ipv4Addr::LOCALHOST, port);

        let mut slow = TcpStream::connect(address).unwrap();
        slow.write_all(b"GET /twitch HTTP/1.1\r\n").unwrap();

        for _ in 0..2 {
            let mut client = TcpStream::connect(address).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            write!(
                client,
                "GET /twitch HTTP/1.1\r\nHost: {HOST}:{port}\r\n\r\n"
            )
            .unwrap();
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            let (headers, html) = response.split_once("\r\n\r\n").unwrap();
            assert!(headers.starts_with("HTTP/1.1 200 OK\r\n"));
            assert!(headers.contains("Referrer-Policy: strict-origin-when-cross-origin\r\n"));
            assert!(headers.contains("frame-src https://player.twitch.tv; frame-ancestors 'none'"));
            assert!(headers.contains(&format!("\r\nContent-Length: {}", html.len())));
            assert!(!html.contains("<script"));
            assert_eq!(html.matches("<iframe ").count(), 1);
            assert!(html.contains("id=\"twitch-player\" name=\"twitch-player\""));
            assert!(html.contains(&escape_html_attribute(page.frame_url().as_str())));
        }

        drop(page);
        slow.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        match slow.read(&mut [0]) {
            Ok(0) => {}
            Err(error) if error.kind() == io::ErrorKind::ConnectionReset => {}
            result => panic!("expected the loopback helper to close the connection: {result:?}"),
        }
    }
}
