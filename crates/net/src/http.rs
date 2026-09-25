//! Just enough HTTP/1.1 client to POST to another service on the same Pi.
//!
//! Scope is deliberately tiny — one request per connection, no body, no
//! chunked responses, no TLS — because the only caller is a local app (clapper)
//! asking `pcctl serve` on loopback to do something. Anything that needs more
//! than that should reach for a real client instead of growing this one.

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

/// Cap on how much of the response is read — plenty for a JSON status line.
const MAX_RESPONSE: u64 = 64 * 1024;

/// What came back: the status code and the raw body.
#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub body: String,
}

impl Response {
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// Sends `POST <path>` with an empty body to `addr` (`host:port`), optionally
/// with a bearer token, and waits up to `timeout` for each of connect, write
/// and read.
pub fn post(
    addr: &str,
    path: &str,
    bearer: Option<&str>,
    timeout: Duration,
) -> io::Result<Response> {
    let target = addr.to_socket_addrs()?.next().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("no address for {addr}"),
        )
    })?;
    let mut stream = TcpStream::connect_timeout(&target, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;

    stream.write_all(request(addr, path, bearer).as_bytes())?;
    stream.flush()?;

    let mut raw = Vec::new();
    stream.take(MAX_RESPONSE).read_to_end(&mut raw)?;
    parse(&String::from_utf8_lossy(&raw))
}

fn request(host: &str, path: &str, bearer: Option<&str>) -> String {
    let auth = bearer.map_or(String::new(), |t| format!("Authorization: Bearer {t}\r\n"));
    format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\n{auth}Content-Length: 0\r\nConnection: close\r\n\r\n"
    )
}

fn parse(raw: &str) -> io::Result<Response> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "malformed HTTP response");
    let status_line = raw.lines().next().ok_or_else(bad)?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or_else(bad)?;
    let body = raw.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    Ok(Response {
        status,
        body: body.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread;

    /// One-shot server: captures the request head, answers with `reply`.
    fn serve_once(reply: &'static str) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                head.push_str(&line);
            }
            (&stream).write_all(reply.as_bytes()).unwrap();
            head
        });
        (addr, handle)
    }

    #[test]
    fn posts_with_bearer_and_reads_the_json_body() {
        let (addr, server) =
            serve_once("HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n{\"ok\":true}");
        let response = post(&addr, "/wake", Some("s3cret"), Duration::from_secs(2)).unwrap();

        let head = server.join().unwrap();
        assert!(head.starts_with("POST /wake HTTP/1.1\r\n"), "{head}");
        assert!(head.contains("Authorization: Bearer s3cret\r\n"), "{head}");
        assert_eq!(response.status, 200);
        assert!(response.is_success());
        assert_eq!(response.body, "{\"ok\":true}");
    }

    #[test]
    fn omits_authorization_without_a_token() {
        let (addr, server) = serve_once("HTTP/1.1 502 Bad Gateway\r\n\r\n");
        let response = post(&addr, "/wake", None, Duration::from_secs(2)).unwrap();

        assert!(!server.join().unwrap().contains("Authorization"));
        assert_eq!(response.status, 502);
        assert!(!response.is_success());
    }

    #[test]
    fn a_closed_port_is_an_error_not_a_hang() {
        // Bind then drop, so the port is known-free.
        let addr = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .to_string();
        assert!(post(&addr, "/wake", None, Duration::from_secs(2)).is_err());
    }

    #[test]
    fn rejects_garbage_instead_of_inventing_a_status() {
        assert!(parse("").is_err());
        assert!(parse("hello\r\n\r\n").is_err());
    }
}
