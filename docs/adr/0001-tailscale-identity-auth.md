# Tailscale identity, not a bearer token, authenticates people

pcctl sits behind `tailscale serve`. Serve provides a real HTTPS name (`<pi>.<tailnet>.ts.net`) and adds the
caller's `Tailscale-User-Login` to every request. pcctl admits only logins on `ALLOWED_USERS`. Before this, a
shared `API_TOKEN` had to be generated, pasted into every phone shortcut, and carried in URLs (`?token=`) that ended
up in histories and logs. Plain `http://100.x` also kept the page from being an installable phone app, because
Chrome requires HTTPS for that.

The header is only trustworthy if nothing but tailscaled can reach the socket. A request *without* the header is
ambiguous: it could be a process on the Pi, or a tagged device coming through serve. So pcctl runs **two
listeners**, and the socket a request arrived on decides the rule:

- `TAILNET_LISTEN_ADDR` (the serve target): must be loopback, requires an Allowed user, and refuses header-less
  requests to the API. The static page and icons are the one exception, on both listeners: they carry no data.
- `LISTEN_ADDR` (Local callers such as clapper and timers): open on loopback. `API_TOKEN` is required only if it
  is bound elsewhere.

## Considered options

- **Keep the bearer token only.** Simple, but it keeps the token-distribution chore and gives no HTTPS.
- **Bind the tailnet IP directly and ask tailscaled's LocalAPI `whois`** for each peer. This works without serve,
  but still gives no HTTPS, and it adds a Unix-socket HTTP client to pcctl.
- **Single listener; clapper sends the token.** This makes a secret mandatory for Local callers, and one
  misconfiguration (an empty token) would let tagged devices through.

## Consequences

- Remote control now depends on Tailscale. That was already true in practice.
- The login is ambient authority. Serve attaches it to every request the phone's browser makes, so a hostile page
  could forge requests across sites. pcctl refuses API requests a browser marks as cross-site (`Sec-Fetch-Site`,
  with `Origin` as the fallback). A bearer token never had this problem.
- `?token=` is gone. `GET /wake` stays for clients that can only open a URL.
- Tailscale's `LoginName` is documented "for display purposes only". This is acceptable for a personal allowlist.
  Moving to app capabilities (`--accept-app-caps`, `Tailscale-App-Capabilities`) is the upgrade path if this ever
  needs real authorization.
