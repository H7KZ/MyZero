//! A small HTTP/1.1 control API — pure std, one thread per connection.
//!
//! Deliberately not a framework: the whole surface is a dozen routes, and
//! keeping it dependency-free means `pcctl` cross-compiles to the Zero 2 with
//! nothing but a linker. TLS is not our job either — `tailscale serve`
//! terminates it in front of the tailnet listener.
//!
//! Two listeners, told apart by the socket a request arrived on (which no
//! client can forge):
//!
//! - **Local** (`LISTEN_ADDR`): Local callers on the Pi — clapper, timers, a
//!   shell. Open on loopback, or bearer-token protected when `API_TOKEN` is set.
//! - **Tailnet** (`TAILNET_LISTEN_ADDR`, loopback only): the target of
//!   `tailscale serve`, which adds `Tailscale-User-Login` to every tailnet
//!   request and strips any client-supplied copy. Only Allowed users get in; a
//!   request without the header (a tagged device, Funnel) is refused.
//!
//! Everything that changes power state is POST, except `/wake`, which is
//! idempotent and also takes GET for clients that can only open a URL. The two
//! destructive actuations additionally demand `confirm=`.
//!
//! The Tailscale identity *is* ambient authority: serve attaches it to every
//! request the phone makes, including one a hostile page in another tab fires
//! at `https://<pi>.ts.net/shutdown`. So every API request a browser marks as
//! cross-site (`Sec-Fetch-Site`, or a foreign `Origin` on older browsers) is
//! refused before auth. Non-browser clients send neither header and pass.

use crate::hardware::Actuation;
use crate::{config, control};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

/// Cap on the request head — nobody legitimately sends more at these routes.
const MAX_HEAD: usize = 8 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(20);
/// Ceiling on connection threads, across both listeners. The Zero 2 has 512 MB
/// and each thread costs a stack; without this, a client that opens sockets
/// and never speaks would walk the Pi into swap. Well above any real usage of
/// a personal power switch.
const MAX_CONNECTIONS: usize = 16;

/// The identity header `tailscale serve` adds for tailnet (non-tagged) users.
const TAILSCALE_LOGIN: &str = "tailscale-user-login";

static LIVE_CONNECTIONS: AtomicUsize = AtomicUsize::new(0);

/// The control page's icons, rendered once by `assets/make_icons.py`.
const ICON_SVG: &[u8] = include_bytes!("../assets/icon.svg");
const ICON_192: &[u8] = include_bytes!("../assets/icon-192.png");
const ICON_512: &[u8] = include_bytes!("../assets/icon-512.png");

/// Which socket a request came in on — the basis of every auth decision.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Listener {
    Local,
    Tailnet,
}

impl Listener {
    fn name(self) -> &'static str {
        match self {
            Listener::Local => "local",
            Listener::Tailnet => "tailnet",
        }
    }
}

/// Who a request was admitted as, for the log line.
#[derive(Debug, PartialEq, Eq)]
enum Caller {
    /// Loopback listener with no token configured.
    Local,
    /// Presented `API_TOKEN`.
    Token,
    /// An Allowed user, by Tailscale login.
    User(String),
}

#[derive(Debug, PartialEq, Eq)]
enum Denial {
    /// No (valid) credentials at all.
    Unauthorized,
    /// A real tailnet user, just not on `ALLOWED_USERS`.
    Forbidden(String),
}

/// Decrements the live-connection count however the thread leaves.
struct ConnectionSlot;

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        LIVE_CONNECTIONS.fetch_sub(1, Ordering::Release);
    }
}

/// Binds `LISTEN_ADDR` (and `TAILNET_LISTEN_ADDR`, if set) and serves until
/// killed.
pub fn serve() -> std::io::Result<()> {
    let cfg = config::get();
    let token = cfg.api_token.trim();

    // An unauthenticated wake/shutdown endpoint reachable off-box is a remote
    // power switch for anyone who can route to it. Loopback is the only place
    // it's defensible. `config::load` already refuses to start in this shape,
    // but the check stays here too as a second, independent guard right
    // before the socket actually opens.
    if token.is_empty() && !config::is_loopback(&cfg.listen_addr) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "refusing to serve on {} without an API_TOKEN — set one in .env (openssl rand -hex 32)",
                cfg.listen_addr
            ),
        ));
    }
    // Same for the tailnet listener: it believes the identity header, so it
    // must be unreachable to anything but the local tailscaled.
    if let Some(addr) = cfg.tailnet_listen_addr.as_deref() {
        if !config::is_loopback(addr) || cfg.allowed_users.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("refusing to serve the tailnet listener on {addr}: it must be loopback, with ALLOWED_USERS set"),
            ));
        }
    }

    // Before accepting anything: let go of any front-panel switch a previous
    // crash left pressed.
    control::release_switches();

    let local = TcpListener::bind(&cfg.listen_addr)?;
    let tailnet = cfg
        .tailnet_listen_addr
        .as_deref()
        .map(TcpListener::bind)
        .transpose()?;

    println!(
        "[pcctl] local:   http://{} — {}",
        cfg.listen_addr,
        if token.is_empty() {
            "no auth (loopback only)"
        } else {
            "bearer token required"
        }
    );
    match &cfg.tailnet_listen_addr {
        Some(addr) => println!(
            "[pcctl] tailnet: http://{addr} — Tailscale identity, allowed: {}",
            cfg.allowed_users.join(", ")
        ),
        None => println!("[pcctl] tailnet: off (TAILNET_LISTEN_ADDR unset)"),
    }
    println!(
        "[pcctl] front-panel switch: {}",
        if control::hardware_available() {
            "wired"
        } else {
            "not configured"
        }
    );

    if let Some(tailnet) = tailnet {
        thread::spawn(move || accept_loop(tailnet, Listener::Tailnet));
    }
    accept_loop(local, Listener::Local);
    Ok(())
}

fn accept_loop(listener: TcpListener, kind: Listener) {
    for stream in listener.incoming() {
        let stream = match stream {
            Ok(stream) => stream,
            Err(e) => {
                eprintln!("[pcctl] accept failed: {e}");
                continue;
            }
        };

        if LIVE_CONNECTIONS.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
            LIVE_CONNECTIONS.fetch_sub(1, Ordering::Release);
            // Answered inline rather than from a thread — that's the whole
            // point of the cap.
            let _ = refuse(stream);
            continue;
        }

        thread::spawn(move || {
            let _slot = ConnectionSlot;
            if let Err(e) = handle(stream, kind) {
                eprintln!("[pcctl] connection error: {e}");
            }
        });
    }
}

fn refuse(mut stream: TcpStream) -> std::io::Result<()> {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    write_response(
        &mut stream,
        Response::json(
            503,
            r#"{"ok":false,"error":"too many connections"}"#.into(),
            &[("Retry-After", "1")],
        ),
    )
}

fn handle(stream: TcpStream, kind: Listener) -> std::io::Result<()> {
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;

    let mut reader = BufReader::new(stream.try_clone()?);
    let Some(request) = read_head(&mut reader)? else {
        return Ok(()); // empty or oversized request — drop it
    };
    let (path, query) = split_once_or(&request.target, '?');

    // The page and its icons carry no data, so they're served to anyone who
    // can reach the socket — the browser fetches a PWA manifest without
    // credentials, and the page itself asks for a token when it needs one.
    if let Some(response) = asset(&request.method, path) {
        return write_response(&mut stream.try_clone()?, response);
    }

    if cross_site(
        request.sec_fetch_site.as_deref(),
        request.origin.as_deref(),
        request.host.as_deref(),
    ) {
        println!(
            "[pcctl] {} cross-site {} {path} → 403",
            kind.name(),
            request.method
        );
        return write_response(
            &mut stream.try_clone()?,
            Response::json(
                403,
                r#"{"ok":false,"error":"cross-site request refused"}"#.into(),
                &[],
            ),
        );
    }

    let cfg = config::get();
    let (who, response) = match authorize(
        kind,
        request.auth.as_deref(),
        request.tailscale_login.as_deref(),
        cfg.api_token.trim(),
        &cfg.allowed_users,
    ) {
        Ok(caller) => (caller_label(&caller), route(&request.method, path, query)),
        Err(Denial::Unauthorized) => {
            // Only the local listener takes a token, so only it invites one.
            let challenge: &[(&str, &str)] = if kind == Listener::Local {
                &[("WWW-Authenticate", "Bearer")]
            } else {
                &[]
            };
            (
                "anonymous".to_string(),
                Response::json(
                    401,
                    r#"{"ok":false,"error":"unauthorized"}"#.into(),
                    challenge,
                ),
            )
        }
        Err(Denial::Forbidden(login)) => {
            let body = format!(
                r#"{{"ok":false,"error":"{} is not in ALLOWED_USERS"}}"#,
                escape(&login)
            );
            (login, Response::json(403, body, &[]))
        }
    };

    println!(
        "[pcctl] {} {who} {} {path} → {}",
        kind.name(),
        request.method,
        response.status
    );
    write_response(&mut stream.try_clone()?, response)
}

/// Decides whether a request may reach the API.
///
/// On the tailnet listener the login is compared case-insensitively. Logins
/// are e-mail addresses; tailscale RFC 2047-encodes non-ASCII values, which
/// would then simply fail to match — fail closed.
fn authorize(
    kind: Listener,
    bearer_header: Option<&str>,
    tailscale_login: Option<&str>,
    api_token: &str,
    allowed_users: &[String],
) -> Result<Caller, Denial> {
    match kind {
        Listener::Local => {
            if api_token.is_empty() {
                return Ok(Caller::Local); // config guarantees loopback here
            }
            let presented = bearer_header
                .and_then(|a| a.strip_prefix("Bearer "))
                .map(str::trim);
            match presented {
                Some(t) if constant_time_eq(t.as_bytes(), api_token.as_bytes()) => {
                    Ok(Caller::Token)
                }
                _ => Err(Denial::Unauthorized),
            }
        }
        Listener::Tailnet => {
            let login = tailscale_login
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .ok_or(Denial::Unauthorized)?;
            let lowered = login.to_lowercase();
            if allowed_users.contains(&lowered) {
                Ok(Caller::User(login.to_string()))
            } else {
                Err(Denial::Forbidden(login.to_string()))
            }
        }
    }
}

/// Did a browser send this on behalf of some other site?
///
/// `Sec-Fetch-Site` is authoritative where present (every current browser):
/// only the page itself (`same-origin`) or the user typing/bookmarking the URL
/// (`none`) may act. `same-site` is refused too — other `*.ts.net` names are
/// other people's machines. Without it, fall back to comparing `Origin` with
/// `Host`. Neither header — curl, HTTP Shortcuts, clapper — is not a browser.
fn cross_site(sec_fetch_site: Option<&str>, origin: Option<&str>, host: Option<&str>) -> bool {
    if let Some(site) = sec_fetch_site {
        return !matches!(site.trim(), "same-origin" | "none");
    }
    let Some(origin) = origin else {
        return false;
    };
    let origin_host = origin
        .trim()
        .split_once("://")
        .map_or("", |(_, rest)| rest.trim_end_matches('/'));
    host.is_none_or(|h| !origin_host.eq_ignore_ascii_case(h.trim()))
}

fn caller_label(caller: &Caller) -> String {
    match caller {
        Caller::Local => "local-caller".into(),
        Caller::Token => "token".into(),
        Caller::User(login) => login.clone(),
    }
}

fn asset(method: &str, path: &str) -> Option<Response> {
    if method != "GET" {
        return None;
    }
    Some(match path {
        "/" => Response::new(
            200,
            "text/html; charset=utf-8",
            INDEX_PAGE.as_bytes().to_vec(),
        ),
        "/manifest.webmanifest" => Response::new(
            200,
            "application/manifest+json",
            MANIFEST.as_bytes().to_vec(),
        )
        .cacheable(),
        "/icon.svg" => Response::new(200, "image/svg+xml", ICON_SVG.to_vec()).cacheable(),
        "/icon-192.png" => Response::new(200, "image/png", ICON_192.to_vec()).cacheable(),
        "/icon-512.png" => Response::new(200, "image/png", ICON_512.to_vec()).cacheable(),
        _ => return None,
    })
}

fn route(method: &str, path: &str, query: &str) -> Response {
    match (method, path) {
        ("GET", "/status") => outcome_json(control::status()),
        ("GET" | "POST", "/wake") => {
            let wait = matches!(param(query, "wait").as_deref(), Some("1" | "true" | "yes"));
            outcome_json(control::wake(wait))
        }
        ("POST", "/sleep") => outcome_json(control::sleep()),
        ("POST", "/shutdown") => outcome_json(control::shutdown()),
        ("POST", "/press") => actuation_json(Actuation::Press, query),
        ("POST", "/force-off") => actuation_json(Actuation::ForceOff, query),
        ("POST", "/reset") => actuation_json(Actuation::Reset, query),
        // A GET that changes power state is one browser prefetch away from an
        // accidental shutdown, so only /wake (idempotent) gets that treatment.
        ("GET", "/sleep" | "/shutdown" | "/press" | "/force-off" | "/reset") => Response::json(
            405,
            r#"{"ok":false,"error":"use POST"}"#.into(),
            &[("Allow", "POST")],
        ),
        _ => Response::json(404, r#"{"ok":false,"error":"not found"}"#.into(), &[]),
    }
}

fn actuation_json(what: Actuation, query: &str) -> Response {
    let confirmed = param(query, "confirm").as_deref() == Some(what.name());
    outcome_json(control::actuate(what, confirmed))
}

fn outcome_json(outcome: control::Outcome) -> Response {
    let state = outcome
        .state
        .map_or("null".to_string(), |s| format!("\"{}\"", s.name()));
    let body = format!(
        r#"{{"ok":{},"message":"{}","state":{state},"hardware":{},"host":"{}","mac":"{}"}}"#,
        outcome.ok,
        escape(&outcome.message),
        control::hardware_available(),
        escape(&config::get().pc_host),
        escape(&config::get().pc_mac),
    );
    Response::json(if outcome.ok { 200 } else { 502 }, body, &[])
}

// ── Request parsing ───────────────────────────────────────────────────────

struct Request {
    method: String,
    target: String,
    auth: Option<String>,
    tailscale_login: Option<String>,
    sec_fetch_site: Option<String>,
    origin: Option<String>,
    host: Option<String>,
}

/// Reads the request line + headers, then discards any declared body.
fn read_head(reader: &mut BufReader<TcpStream>) -> std::io::Result<Option<Request>> {
    let mut head = String::new();
    let mut total = 0;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        total += n;
        if n == 0 || total > MAX_HEAD {
            return Ok(None);
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        head.push_str(&line);
    }

    let Some(mut request) = parse_head(&head) else {
        return Ok(None);
    };

    // Drain the body so the client sees our response instead of a reset.
    let content_length = request.content_length.take().unwrap_or(0);
    if content_length > 0 {
        let mut sink = Vec::new();
        reader
            .take(content_length.min(MAX_HEAD) as u64)
            .read_to_end(&mut sink)?;
    }

    Ok(Some(request.request))
}

struct ParsedHead {
    request: Request,
    content_length: Option<usize>,
}

fn parse_head(head: &str) -> Option<ParsedHead> {
    let mut lines = head.lines();
    let mut parts = lines.next()?.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return None;
    };

    let mut auth = None;
    let mut tailscale_login = None;
    let mut sec_fetch_site = None;
    let mut origin = None;
    let mut host = None;
    let mut content_length = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "authorization" => auth = Some(value.to_string()),
            TAILSCALE_LOGIN => tailscale_login = Some(value.to_string()),
            "sec-fetch-site" => sec_fetch_site = Some(value.to_string()),
            "origin" => origin = Some(value.to_string()),
            "host" => host = Some(value.to_string()),
            "content-length" => content_length = value.parse().ok(),
            _ => {}
        }
    }

    Some(ParsedHead {
        request: Request {
            method: method.to_ascii_uppercase(),
            target: target.to_string(),
            auth,
            tailscale_login,
            sec_fetch_site,
            origin,
            host,
        },
        content_length,
    })
}

/// Compares without an early exit, so a wrong token leaks no length/prefix hint.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Reads one query parameter, percent-decoded.
fn param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = split_once_or(pair, '=');
        (k == key).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                match u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    Ok(byte) => {
                        out.push(byte);
                        i += 3;
                    }
                    // Not a real escape — pass the '%' through unchanged.
                    Err(_) => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn split_once_or(s: &str, sep: char) -> (&str, &str) {
    s.split_once(sep).unwrap_or((s, ""))
}

// ── Responses ─────────────────────────────────────────────────────────────

struct Response {
    status: u16,
    content_type: &'static str,
    cache_control: &'static str,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Response {
    fn new(status: u16, content_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            status,
            content_type,
            cache_control: "no-store",
            headers: vec![],
            body,
        }
    }

    fn json(status: u16, body: String, extra: &[(&str, &str)]) -> Self {
        let mut response = Self::new(status, "application/json; charset=utf-8", body.into_bytes());
        response.headers = extra
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        response
    }

    /// Static assets that never change between builds.
    fn cacheable(mut self) -> Self {
        self.cache_control = "public, max-age=86400";
        self
    }
}

fn write_response(stream: &mut TcpStream, response: Response) -> std::io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "OK",
    };
    let mut head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: {}\r\nConnection: close\r\n",
        response.status,
        response.content_type,
        response.body.len(),
        response.cache_control,
    );
    for (name, value) in &response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");

    stream.write_all(head.as_bytes())?;
    stream.write_all(&response.body)?;
    stream.flush()
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

// ── The control page ──────────────────────────────────────────────────────

const MANIFEST: &str = r##"{
  "name": "pcctl — PC power",
  "short_name": "PC power",
  "start_url": "/",
  "scope": "/",
  "display": "standalone",
  "background_color": "#15171a",
  "theme_color": "#15171a",
  "icons": [
    { "src": "/icon-192.png", "sizes": "192x192", "type": "image/png", "purpose": "any maskable" },
    { "src": "/icon-512.png", "sizes": "512x512", "type": "image/png", "purpose": "any maskable" },
    { "src": "/icon.svg", "sizes": "any", "type": "image/svg+xml" }
  ]
}"##;

/// The phone-sized control page. Static: everything it shows comes from
/// `/status`, so it holds no data and can be served before auth. Behind
/// `tailscale serve` it needs no login at all; on a token-protected local
/// listener it asks once and keeps the token in localStorage.
const INDEX_PAGE: &str = r##"<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="theme-color" content="#15171a">
<link rel="manifest" href="/manifest.webmanifest">
<link rel="icon" href="/icon.svg" type="image/svg+xml">
<link rel="apple-touch-icon" href="/icon-192.png">
<title>PC power</title>
<style>
  :root { color-scheme: light dark; font-family: system-ui, sans-serif;
          --bg: #f4f5f7; --fg: #15171a; --muted: #5d636b; --card: #ffffff; --line: #d9dce1;
          --running: #1f9d55; --asleep: #3b6fd8; --off: #6b7280; --bad: #d64545; }
  @media (prefers-color-scheme: dark) {
    :root { --bg: #15171a; --fg: #eceef1; --muted: #9aa1ab; --card: #1f2226; --line: #33373d; }
  }
  body { background: var(--bg); color: var(--fg); max-width: 26rem; margin: 0 auto;
         padding: 1.5rem 1rem 3rem; }
  #state { display: flex; align-items: center; gap: .7rem; font-size: 1.6rem; font-weight: 600;
           margin: .5rem 0 .2rem; text-transform: capitalize; }
  #dot { width: .9rem; height: .9rem; border-radius: 50%; background: var(--off); flex: none; }
  #host { color: var(--muted); font-size: .85rem; margin: 0 0 1.4rem; }
  button { display: block; width: 100%; padding: 1.05rem; margin: .55rem 0; font: inherit;
           font-size: 1.05rem; border-radius: .8rem; border: 1px solid var(--line);
           background: var(--card); color: inherit; cursor: pointer; }
  button.primary { background: var(--fg); color: var(--bg); border-color: var(--fg); font-weight: 600; }
  button:disabled { opacity: .5; cursor: progress; }
  details { margin-top: 1.4rem; }
  summary { cursor: pointer; color: var(--muted); padding: .4rem 0; }
  details button { border-color: var(--bad); }
  .warn { font-size: .85rem; color: var(--muted); }
  #out { margin-top: 1.2rem; padding: .8rem; border-radius: .6rem; background: var(--card);
         border: 1px solid var(--line); font: .85rem/1.45 ui-monospace, monospace;
         white-space: pre-wrap; min-height: 2.6rem; overflow-wrap: anywhere; }
</style>
<div id="state"><span id="dot"></span><span id="label">…</span></div>
<p id="host">&nbsp;</p>
<button id="wake" class="primary" onclick="act('POST','/wake?wait=1','Waking — this can take a minute…')">Wake</button>
<button id="sleep" onclick="act('POST','/sleep','Putting it to sleep…')">Sleep</button>
<button id="shutdown" onclick="if (confirm('Shut the PC down?')) act('POST','/shutdown','Shutting down…')">Shut down</button>
<details id="hardware" hidden>
  <summary>Front-panel switch</summary>
  <button onclick="act('POST','/press','Pressing the power switch…')">Press (like the case switch)</button>
  <p class="warn">These cut power without asking Windows. Unsaved work is lost.</p>
  <button onclick="danger('/force-off','force-off')">Force off (hold power)</button>
  <button onclick="danger('/reset','reset')">Hard reset</button>
</details>
<div id="out">…</div>
<script>
const $ = (id) => document.getElementById(id);
const COLORS = { running: 'var(--running)', asleep: 'var(--asleep)', off: 'var(--off)',
                 down: 'var(--off)', unresponsive: 'var(--bad)' };
const TOKEN_KEY = 'pcctl-token';
let busy = false;

function storedToken() { try { return localStorage.getItem(TOKEN_KEY); } catch { return null; } }
function storeToken(t) { try { localStorage.setItem(TOKEN_KEY, t); } catch {} }

async function api(method, path, retried) {
  const headers = {};
  const token = storedToken();
  if (token) headers.Authorization = 'Bearer ' + token;
  const r = await fetch(path, { method, headers });
  // Only the local listener invites a token; the tailnet one never will.
  if (r.status === 401 && !retried && r.headers.get('WWW-Authenticate') === 'Bearer') {
    const t = prompt('API token for pcctl');
    if (t) { storeToken(t.trim()); return api(method, path, true); }
  }
  return r.json();
}

function show(j) {
  if (j.state) {
    $('label').textContent = j.state;
    $('dot').style.background = COLORS[j.state] || 'var(--off)';
    $('wake').classList.toggle('primary', j.state !== 'running');
    $('sleep').classList.toggle('primary', j.state === 'running');
  }
  if (j.host) $('host').textContent = j.host + ' · ' + j.mac;
  if (j.hardware !== undefined) $('hardware').hidden = !j.hardware;
  $('out').textContent = (j.ok ? '✓ ' : '✗ ') + (j.message || j.error);
}

async function act(method, path, pending) {
  if (busy) return;
  busy = true;
  document.querySelectorAll('button').forEach((b) => (b.disabled = true));
  $('out').textContent = pending;
  try { show(await api(method, path)); } catch (e) { $('out').textContent = '✗ ' + e; }
  busy = false;
  document.querySelectorAll('button').forEach((b) => (b.disabled = false));
}

async function refresh() {
  if (busy || document.hidden) return;
  try { show(await api('GET', '/status')); } catch (e) { $('out').textContent = '✗ ' + e; }
}

function danger(path, verb) {
  if (!confirm('This cuts power without asking Windows. Unsaved work is lost.\n\nContinue?')) return;
  act('POST', path + '?confirm=' + verb, verb + '…');
}

refresh();
setInterval(refresh, 15000);
document.addEventListener('visibilitychange', refresh);
</script>
"##;

#[cfg(test)]
mod tests {
    use super::*;

    fn allowed() -> Vec<String> {
        vec!["me@example.com".to_string()]
    }

    #[test]
    fn parses_query_params() {
        assert_eq!(
            param("wait=1&confirm=reset", "confirm").as_deref(),
            Some("reset")
        );
        assert_eq!(param("wait=1", "confirm"), None);
        assert_eq!(param("", "confirm"), None);
        assert_eq!(param("flag", "flag").as_deref(), Some(""));
    }

    #[test]
    fn decodes_percent_escapes_in_params() {
        assert_eq!(param("x=a%2Bb%2Fc", "x").as_deref(), Some("a+b/c"));
        assert_eq!(param("x=a+b", "x").as_deref(), Some("a b"));
        // A stray '%' is data, not a malformed escape to choke on.
        assert_eq!(param("x=100%", "x").as_deref(), Some("100%"));
        assert_eq!(param("x=%zz", "x").as_deref(), Some("%zz"));
    }

    #[test]
    fn constant_time_eq_still_compares_correctly() {
        assert!(constant_time_eq(b"secret", b"secret"));
        assert!(!constant_time_eq(b"secret", b"secreT"));
        assert!(!constant_time_eq(b"secret", b"secret2"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn escapes_json_hostile_characters() {
        assert_eq!(escape(r#"a"b\c"#), r#"a\"b\\c"#);
        assert_eq!(escape("line\nbreak"), "line\\nbreak");
        assert_eq!(escape("\u{1}"), "\\u0001");
    }

    #[test]
    fn destructive_routes_are_post_only() {
        for path in ["/sleep", "/shutdown", "/press", "/force-off", "/reset"] {
            assert_eq!(route("GET", path, "").status, 405, "GET {path}");
        }
    }

    #[test]
    fn parses_the_headers_auth_depends_on() {
        let parsed = parse_head(
            "post /wake?wait=1 HTTP/1.1\r\nAuthorization: Bearer abc\r\n\
             Tailscale-User-Login: Me@Example.com\r\nContent-Length: 4\r\n",
        )
        .unwrap();
        assert_eq!(parsed.request.method, "POST");
        assert_eq!(parsed.request.target, "/wake?wait=1");
        assert_eq!(parsed.request.auth.as_deref(), Some("Bearer abc"));
        assert_eq!(
            parsed.request.tailscale_login.as_deref(),
            Some("Me@Example.com")
        );
        assert_eq!(parsed.content_length, Some(4));
        assert!(parse_head("").is_none());
    }

    #[test]
    fn local_listener_without_a_token_admits_local_callers() {
        assert_eq!(
            authorize(Listener::Local, None, None, "", &[]),
            Ok(Caller::Local)
        );
    }

    #[test]
    fn local_listener_with_a_token_demands_it() {
        let auth = |header| authorize(Listener::Local, header, None, "tok", &[]);
        assert_eq!(auth(Some("Bearer tok")), Ok(Caller::Token));
        assert_eq!(auth(Some("Bearer nope")), Err(Denial::Unauthorized));
        assert_eq!(auth(None), Err(Denial::Unauthorized));
    }

    #[test]
    fn local_listener_ignores_tailscale_headers() {
        // Anyone on the Pi can send that header to the local port — it means
        // nothing there.
        assert_eq!(
            authorize(
                Listener::Local,
                None,
                Some("me@example.com"),
                "tok",
                &allowed()
            ),
            Err(Denial::Unauthorized)
        );
    }

    #[test]
    fn tailnet_listener_admits_allowed_users_case_insensitively() {
        assert_eq!(
            authorize(
                Listener::Tailnet,
                None,
                Some("Me@Example.com"),
                "",
                &allowed()
            ),
            Ok(Caller::User("Me@Example.com".into()))
        );
    }

    #[test]
    fn tailnet_listener_forbids_other_users() {
        assert_eq!(
            authorize(
                Listener::Tailnet,
                None,
                Some("eve@example.com"),
                "",
                &allowed()
            ),
            Err(Denial::Forbidden("eve@example.com".into()))
        );
    }

    #[test]
    fn tailnet_listener_refuses_requests_without_identity() {
        // Tagged devices and Funnel traffic arrive with no login header — and
        // a token is no substitute on this listener.
        assert_eq!(
            authorize(
                Listener::Tailnet,
                Some("Bearer tok"),
                None,
                "tok",
                &allowed()
            ),
            Err(Denial::Unauthorized)
        );
        assert_eq!(
            authorize(Listener::Tailnet, None, Some("  "), "", &allowed()),
            Err(Denial::Unauthorized)
        );
    }

    #[test]
    fn browsers_may_act_only_from_the_page_itself_or_a_typed_url() {
        assert!(!cross_site(
            Some("same-origin"),
            Some("https://pi.x.ts.net"),
            None
        ));
        assert!(!cross_site(Some("none"), None, None));
        assert!(cross_site(Some("cross-site"), None, None));
        assert!(cross_site(Some("same-site"), None, None));
    }

    #[test]
    fn older_browsers_fall_back_to_origin_versus_host() {
        let host = Some("pi.x.ts.net");
        assert!(!cross_site(None, Some("https://pi.x.ts.net"), host));
        assert!(!cross_site(None, Some("https://PI.x.ts.net/"), host));
        assert!(cross_site(None, Some("https://evil.example"), host));
        assert!(cross_site(None, Some("null"), host));
        assert!(cross_site(None, Some("https://pi.x.ts.net"), None));
    }

    #[test]
    fn non_browser_clients_are_not_cross_site() {
        assert!(!cross_site(None, None, Some("127.0.0.1:8080")));
    }

    #[test]
    fn the_page_and_icons_are_public_but_nothing_else_is() {
        for path in [
            "/",
            "/manifest.webmanifest",
            "/icon.svg",
            "/icon-192.png",
            "/icon-512.png",
        ] {
            assert!(asset("GET", path).is_some(), "{path}");
        }
        assert!(asset("GET", "/status").is_none());
        assert!(asset("POST", "/").is_none());
    }

    #[test]
    fn the_page_carries_no_secrets() {
        assert!(!INDEX_PAGE.contains("{host}") && !INDEX_PAGE.contains("token="));
    }
}
