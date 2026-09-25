# pcctl options — primary-source research

Researched 2026-09-25 for the pcctl brainstorm ([handoff](../handoff/2026-09-25-pcctl-brainstorm.md)). Primary
sources only (vendor docs, source code, specs, registry metadata); every claim carries a link. Things I could not
confirm against a primary source are marked **unverified** and collected at the end. Crate dates come from the
crates.io API (`/api/v1/crates/<name>`), pulled 2026-09-25.

> **Headline finding (affects current docs):** the official Moonlight clients (Qt, Android, iOS) have **no
> "HTTP wake URL" / "Configure Wake" feature** — they send only UDP magic packets (§5). `apps/pcctl/README.md`
> ("Waking straight from Moonlight"), `docs/remote-pc-usage.md` (§"Moonlight's own wake", the sofa scenario,
> checklist step 6) and `docs/remote-pc-setup.md` (step 8) describe a feature the source does not contain.
> `GET /wake` + `?token=` exist in `http.rs` to serve it.

---

## 1. Tailscale identity instead of bearer tokens

**`tailscale serve` identity headers** ([Serve KB](https://tailscale.com/kb/1312/serve)):

- Serve adds `Tailscale-User-Login` (e.g. `alice@example.com`), `Tailscale-User-Name` (display name) and
  `Tailscale-User-Profile-Pic` (URL, if any). Non-ASCII values are RFC 2047 "Q"-encoded.
- Populated for **tailnet traffic only** (including users on shared devices); **not** populated for tagged
  devices; **Funnel traffic does not carry identity headers**.
- Serve strips client-supplied copies of these headers (anti-spoofing).
- Tailscale's own warning: if you authenticate on these headers, the backend should **listen on localhost only**,
  otherwise anyone who can reach it directly can forge them. Serve proxies only to `http://127.0.0.1` targets
  ([serve CLI ref](https://tailscale.com/kb/1242/tailscale-serve)).
- `Tailscale-App-Capabilities`: serialized JSON of selected app capabilities, forwarded only for caps named via
  `--accept-app-caps=<cap1,cap2,…>`; needs **Tailscale v1.92+** ([Serve KB](https://tailscale.com/kb/1312/serve),
  [CLI ref](https://tailscale.com/kb/1242/tailscale-serve)). Example value in docs:
  `=?utf-8?q?{"example.com/cap/monitoring":[{"role":"…"}]}?=` (RFC 2047-wrapped JSON).
- `--bg` makes the serve config persistent across reboots / tailscaled restarts
  ([CLI ref](https://tailscale.com/kb/1242/tailscale-serve)). Serve requires HTTPS certs enabled in the tailnet
  ([Serve KB](https://tailscale.com/kb/1312/serve)).

**HTTPS certs** ([Enabling HTTPS](https://tailscale.com/kb/1153/enabling-https)): Let's Encrypt via DNS-01 on
`*.ts.net`; name form `machine.tailnet-name.ts.net`; private key stays on the device. **Machine names are published
in Certificate Transparency logs** — don't enable if names are sensitive. LE certs last 90 days; with plain
`tailscale cert` renewal is your job.

**LocalAPI `whois`** (for a service bound directly on the Tailscale IP, where there's no proxy to add headers):

- Socket on Linux: `/var/run/tailscale/tailscaled.sock` (falls back to `tailscaled.sock` if `/var/run` is absent)
  ([paths.go](https://github.com/tailscale/tailscale/blob/main/paths/paths.go)).
- Request: `GET /localapi/v0/whois?addr=<ip:port>` (optional `&proto=`), HTTP `Host: local-tailscaled.sock`
  ([client/local/local.go](https://github.com/tailscale/tailscale/blob/main/client/local/local.go)); `WhoIs` is
  marked "considered a stable API" there.
- Permission: handler needs `PermitRead` ([localapi.go](https://github.com/tailscale/tailscale/blob/main/ipn/localapi/localapi.go));
  any Unix-socket connection gets read permission, write depends on root/operator
  ([ipnserver/server.go](https://github.com/tailscale/tailscale/blob/main/ipn/ipnserver/server.go)) → the
  unprivileged `zero` user can call whois.
- Response `apitype.WhoIsResponse` = `{ "Node": {...}, "UserProfile": {...}, "CapMap": {...} }`; Node/UserProfile
  never nil on success ([apitype.go](https://github.com/tailscale/tailscale/blob/main/client/tailscale/apitype/apitype.go)).
  `UserProfile` = `ID`, `LoginName`, `DisplayName`, `ProfilePicURL`, `Groups`; source comment says `LoginName` is
  "for display purposes only" ([tailcfg.go](https://github.com/tailscale/tailscale/blob/main/tailcfg/tailcfg.go)).
  `CapMap` = `map[cap][]RawMessage` passed through from policy "to the application via the WhoIs API" (same file).

**tsnet for Rust:**

- Official: [`tailscale/tailscale-rs`](https://github.com/tailscale/tailscale-rs) (crate `tailscale`, BSD-3,
  Tokio-based). README: under active development, **no compatibility guarantees**, direct NAT traversal
  incomplete (DERP fallback); platforms Linux x86_64/ARM64, macOS ARM64, Windows x86_64; peer lookups listed as
  "coming soon" — **no whois-equivalent yet**. Tailscale's preview post calls it unstable/insecure until audited
  ([blog](https://tailscale.com/blog/tailscale-rs-rust-tsnet-library-preview)).
- Unofficial: `tsnet` crate wrapping the C `libtailscale` (Go tsnet under the hood)
  ([passcod/libtailscale](https://github.com/passcod/libtailscale)) — drags a Go runtime into the binary.

**Grants / app capabilities** ([grants](https://tailscale.com/kb/1324/grants),
[app capabilities](https://tailscale.com/kb/1537/grants-app-capabilities)):

- Grants are deny-by-default; `"ip": ["tcp:443"]` restricts network access to a port.
- Custom caps: `"app": { "example.com/cap/custom-app": [ {…config…} ] }` in a grant; name must be
  `{domain}/{path}`, `tailscale.com`/`tailscale.io` reserved, use a domain you control.
- **Tailscale does not enforce app caps** — the app reads them (`tailscale whois`, LocalAPI `CapMap`, serve's
  `Tailscale-App-Capabilities` header, or tsnet) and enforces them itself.

### Implications for pcctl

- Cleanest swap for the bearer token: `pcctl serve` on `127.0.0.1:8080` + `tailscale serve --bg --https=443
  http://127.0.0.1:8080` on the Pi → free valid HTTPS on `pi.<tailnet>.ts.net` (also unlocks PWA, §4) and
  identity via `Tailscale-User-Login`. This *keeps* the loopback invariant rather than bending it.
- Authorise on something stable (grants + `--accept-app-caps` with e.g. `<yourdomain>/cap/pcctl` carrying
  `{"verbs":["wake","sleep"]}`), not on `LoginName` string equality. App-caps header needs tailscaled ≥ 1.92 on the Pi.
- Alternative without serve: bind the Tailscale IP, call whois over the Unix socket per request (tiny HTTP/1.0
  over `UnixStream`, std-only). Loses HTTPS.
- Keep a token path for non-tailnet callers (HA on LAN, scripts) — identity headers only exist on serve'd tailnet
  requests. Grants `ip: ["tcp:443"]` from `autogroup:member` → `tag:pi` narrows network reach regardless.
- Skip tailscale-rs/tsnet: experimental, Tokio, no whois; tailscaled is already on the Pi.

## 2. Tiny Rust HTTP options for the Zero 2 size budget

No crate below publishes binary-size figures — "not published" throughout. Deps = direct normal deps on
crates.io for the latest version (transitive count not published).

| Crate | Latest (date) | Direct deps (required / total) | Model | TLS |
|---|---|---|---|---|
| [tiny_http](https://docs.rs/tiny_http/0.12.0/tiny_http/) | 0.12.0 (2022-10-06); last commit 2023-05-16 ([repo](https://github.com/tiny-http/tiny-http)) | 4 / 8 (`ascii`, `chunked_transfer`, `httpdate`, `log`) | sync; you call `server.recv()` from your own worker threads | optional `openssl` / `rustls` features |
| [rouille](https://docs.rs/rouille/latest/rouille/) | 3.6.2 (2023-04-24); last commit 2025-06-17 ([repo](https://github.com/tomaka/rouille)) | 14 / 16 (incl. `tiny_http`, `chrono`, `serde_json`, `rand`, `multipart`, `threadpool`) | sync, thread pool (`start_server_with_pool`) | none documented |
| [astra](https://docs.rs/astra/latest/astra/) | 0.4.0 (2024-11-07); last commit 2025-01-12 ([repo](https://github.com/ibraheemdev/astra)) | 6 / 6 (`hyper`, `hyper-util`, `mio`, …) | blocking handlers on a worker pool, small mio loop on a background thread; HTTP/1+2 over hyper; timer features unsupported | none; docs say put a proxy in front |
| [may_minihttp](https://github.com/Xudong-Huang/may_minihttp) | 0.1.11 (2024-09-22); last commit 2026-05-06 | 7 / 7 (`may`, `httparse`, …) | stackful coroutines (`may`); TechEmpower-oriented | not documented |
| [axum](https://docs.rs/axum/latest/axum/) | 0.8.9 (2026-04-14) | 17 / 33 | async; "designed to work with tokio and hyper", runtime independence not a goal; `axum::serve` behind `tokio` feature | via external crates |
| [hyper](https://docs.rs/hyper/latest/hyper/) | 1.11.1 (2026-08-28) | 4 / 17 | async, low-level "building block"; features `http1`/`http2`/`server`/`client`; runtime-agnostic via [`hyper::rt`](https://docs.rs/hyper/latest/hyper/rt/index.html) | via external crates |
| [tokio](https://docs.rs/tokio/latest/tokio/runtime/index.html) (for axum/hyper) | 1.53.1 (2026-07-20) | — | current-thread scheduler needs only `rt` feature; multi-thread needs `rt-multi-thread` | — |

Notes: `may` README caveats — no thread-blocking calls, TLS (thread-local) hazards across yields, coroutine stack
overflow = segfault ([may](https://github.com/Xudong-Huang/may)). tiny_http has had no release in ~4 years.

### Implications for pcctl

- If the Pi fronts pcctl with `tailscale serve` (§1), **no TLS is needed in-process** — every candidate qualifies.
- Nothing published justifies a size claim; measure: build each spike with the repo's `opt-level="z"`/LTO/strip
  profile and compare `ls -l` of the stripped aarch64 binary.
- Sync, few deps, fits the existing thread-per-conn + gate model: tiny_http (stale) or astra (hyper parser,
  blocking handlers). axum/hyper pull Tokio; justified only if an async MQTT client (§3) already brings Tokio in.
- rouille's required deps (chrono, rand, serde_json, multipart…) are heavy for ~8 routes; may_minihttp's coroutine
  caveats are a poor fit for handlers that block on SSH/child processes.

## 3. Home Assistant integration

**MQTT discovery** ([MQTT integration](https://www.home-assistant.io/integrations/mqtt/)):

- Topic `<discovery_prefix>/<component>/[<node_id>/]<object_id>/config`, default prefix `homeassistant`.
- Device-level alternative: `<discovery_prefix>/device/<object_id>/config` with components under `"cmps"`, each
  with `"platform"` and `"unique_id"`.
- Delete: publish empty retained payload to the config topic. HA publishes birth `online` on
  `homeassistant/status`; devices should re-send discovery on it. Retained discovery messages recommended.
- Availability: `availability_topic` + `payload_available` (`online`) / `payload_not_available` (`offline`), or
  an `availability` list with `availability_mode` (`all`/`any`/`latest`).
- `unique_id` required for entity management / device grouping.

Per-platform fields:

- [`button`](https://www.home-assistant.io/integrations/button.mqtt/): `command_topic` (required),
  `payload_press` default `PRESS`, `device_class` (e.g. `restart`), `retain` default false, `qos` default 0.
- [`binary_sensor`](https://www.home-assistant.io/integrations/binary_sensor.mqtt/): `state_topic` (required),
  `payload_on` `ON` / `payload_off` `OFF`, `expire_after`, `off_delay`, `device_class`.
- [`switch`](https://www.home-assistant.io/integrations/switch.mqtt/): `command_topic` (required),
  `state_topic`, `payload_on`/`payload_off` (`ON`/`OFF`), `optimistic` default true iff no `state_topic`.

**Built-in [`wake_on_lan`](https://www.home-assistant.io/integrations/wake_on_lan/)**: action
`wake_on_lan.send_magic_packet` (`mac`, `broadcast_address` default `255.255.255.255`, `broadcast_port`); a
**switch** platform with optional `host` whose state comes from `ping` (binary must be on `$PATH`) and an optional
`turn_off` action; UI-created **button** that only wakes. So HA already covers wake + ping-status + a hook for
off — but runs wherever HA runs (needs L2 reach to the PC; no Docker-networking guidance in the doc).
[`rest_command`](https://www.home-assistant.io/integrations/rest_command/) supports `headers`, `method`,
`payload`; default `timeout` 10 s.

**Rust MQTT:** [rumqttc](https://docs.rs/rumqttc/latest/rumqttc/struct.Client.html) 0.25.1 (2025-11-21) has a
synchronous `Client` + `Connection` (iterate/poll it on a thread), but the sync client **builds a Tokio
current-thread runtime internally** ([client.rs](https://github.com/bytebeamio/rumqtt/blob/main/rumqttc/src/client.rs));
Tokio is a required dep. Last Will via `MqttOptions::set_last_will`
([docs](https://docs.rs/rumqttc/latest/rumqttc/struct.MqttOptions.html)) — maps onto HA availability.

### Implications for pcctl

- Cheapest HA path needs **no pcctl code**: HA `rest_command` → pcctl HTTP (bearer header), plus HA's own WoL
  switch or a REST sensor on `/status`. Don't use `wait=1` from HA (10 s default timeout).
- MQTT discovery in pcctl = buttons (wake/sleep/shutdown/press), `binary_sensor` for "up" (probe) and "LED",
  LWT → `availability`. Cost: a broker + rumqttc ⇒ Tokio in the binary even using the sync API. If Tokio arrives
  this way, axum/hyper (§2) become marginal extra.
- Scope question: if HA exists, HA can own UI/automation/scheduling; pcctl stays the L2-adjacent actuator
  (WoL on the right segment, SSH forced command, GPIO) — the parts HA can't do from elsewhere.

## 4. PWA / phone shortcuts

- **Chrome installability** ([web.dev install criteria](https://web.dev/articles/install-criteria)): manifest with
  `name`/`short_name`, `icons` incl. 192 px and 512 px, `start_url`, `display` ∈ `fullscreen|standalone|minimal-ui|window-controls-overlay`,
  `prefer_related_applications` absent/false; served over HTTPS; engagement heuristic (a click + ~30 s).
- **Service worker**: Chrome dropped the fetch-handler requirement for *menu* install since Chrome 108 (mobile) /
  112 (desktop), but the automatic install *prompt* still needs one
  ([Chrome blog, 2023-12-05](https://developer.chrome.com/blog/update-install-criteria)).
- **Safari iOS/iPadOS 26**: "By default, every website added to the Home Screen opens as a web app"; nothing is
  required beyond HTML + URL; a manifest still adds benefits
  ([WebKit WWDC25](https://webkit.org/blog/16993/news-from-wwdc25-web-technology-coming-this-fall-in-safari-26-beta/)).
- **HTTPS / secure context**: only `https`/`wss`, loopback, `localhost`, `file` are potentially trustworthy
  ([Secure Contexts spec](https://w3c.github.io/webappsec-secure-contexts/)). `http://100.x.y.z` or
  `http://pi.<tailnet>.ts.net` is **not** a secure context → not Chrome-installable, no service worker.
  `tailscale serve` gives a real LE cert on `https://<machine>.<tailnet>.ts.net` (§1) → qualifies.
- **iOS Shortcuts** "Get Contents of URL": methods GET/POST/PUT/PATCH/DELETE; POST/PUT/PATCH add a Request Body
  (JSON, Form, File) ([Apple Support](https://support.apple.com/guide/shortcuts/request-your-first-api-apd58d46713f/ios)).
  Custom **headers are not mentioned** on that page — unverified from Apple docs.
- **Android tiles without writing an app**: HTTP Shortcuts (third-party, open source) — "Invoke from home screen
  widgets, quick settings tiles, or quick access device controls", custom headers, Bearer auth
  ([repo](https://github.com/Waboodoo/HTTP-Shortcuts), [site](https://http-shortcuts.rmy.ch/)).

### Implications for pcctl

- PWA is cheap once HTTPS comes from `tailscale serve`: manifest + two icons, optional no-op-free SW. Without
  HTTPS, iOS 26 still gives a home-screen web app; Android Chrome won't install.
- Token-in-URL (`?token=`) would leak into a PWA's `start_url`/history; serve identity headers (§1) remove the need.
- Phone buttons: iOS Shortcuts (POST OK; header support to confirm on-device), Android HTTP Shortcuts tile. Both
  are clients of the existing API — no new server work.

## 5. Sunshine / Moonlight hooks

**Moonlight WoL (verified in source, default branches as of 2026-09-25):**

- Qt: `NvComputer::wake()` builds a 102-byte magic packet and sends UDP to **every known address of the host +
  `255.255.255.255` + each up NIC's broadcast (+ IPv6 `ff02::1`)**, on static ports **9** and **47009** ("Moonlight
  Internet Hosting Tool") plus **47998, 47999, 48000, 48002, 48010** offset by the host's HTTP base port
  ([nvcomputer.cpp](https://github.com/moonlight-stream/moonlight-qt/blob/master/app/backend/nvcomputer.cpp)).
  Triggered by the "Wake PC" menu item ([PcView.qml](https://github.com/moonlight-stream/moonlight-qt/blob/master/app/gui/PcView.qml))
  and automatically when seeking a known host by name (CLI stream) ([computerseeker.cpp](https://github.com/moonlight-stream/moonlight-qt/blob/master/app/backend/computerseeker.cpp)).
- Android: same port set ([WakeOnLanSender.java](https://github.com/moonlight-stream/moonlight-android/blob/master/app/src/main/java/com/limelight/nvstream/wol/WakeOnLanSender.java));
  home-screen app shortcuts auto-send WoL (up to 10 tries) if the PC is offline
  ([ShortcutTrampoline.java](https://github.com/moonlight-stream/moonlight-android/blob/master/app/src/main/java/com/limelight/ShortcutTrampoline.java)).
- iOS: same scheme, "Wake PC" in the long-press menu ([WakeOnLanManager.m](https://github.com/moonlight-stream/moonlight-ios/blob/master/Limelight/Network/WakeOnLanManager.m)).
- MAC comes from the host's `serverinfo` XML `mac` field ([nvcomputer.cpp](https://github.com/moonlight-stream/moonlight-qt/blob/master/app/backend/nvcomputer.cpp)),
  which Sunshine fills via `platf::get_mac_address` ([Sunshine nvhttp.cpp](https://github.com/LizardByte/Sunshine/blob/master/src/nvhttp.cpp)).
- **No HTTP-URL wake hook** found in any of the three clients (grep of full source trees for wake/URL options;
  only UDP WoL paths exist).

**Sunshine prep commands** ([configuration.md](https://github.com/LizardByte/Sunshine/blob/master/docs/configuration.md),
[app_examples.md](https://github.com/LizardByte/Sunshine/blob/master/docs/app_examples.md)):
`global_prep_cmd = [{"do": "...", "undo": "...", "elevated": true}]` runs before/after all apps; a failing prep
command aborts the app start. Per-app `prep-cmd` has the same do/undo/elevated shape, plus `detached` commands
and `exclude-global-prep-cmd`; env vars like `SUNSHINE_CLIENT_WIDTH/HEIGHT/FPS/HDR` are available. Undo commands
are executed by `process.cpp` ([source](https://github.com/LizardByte/Sunshine/blob/master/src/process.cpp)).
**No wake-on-demand / power setting** in Sunshine's configuration reference.

### Implications for pcctl

- The documented "Moonlight HTTP-wake → `/wake?token=…&wait=1`" flow doesn't exist upstream — fix the three docs;
  `GET /wake` and `?token=` lose their stated reason (reconsider POST-only + header-only auth).
- Moonlight already wakes on the **LAN**. Over Tailscale it unicasts to the PC's addresses — asleep PC ⇒ its
  tailscaled is asleep ⇒ packets go nowhere (inference). Options: (a) phone → pcctl `/wake` first, then Moonlight;
  (b) Pi as Tailscale **subnet router**, add the PC in Moonlight by LAN IP so its unicast WoL is routed via the Pi
  (depends on the Pi's ARP entry for a sleeping PC — **unverified**); (c) pcctl listens on UDP 9/47009 on the Pi
  and re-broadcasts magic packets — only helps if Moonlight targets the Pi's address, which it doesn't for a
  paired host (inference).
- Sunshine `undo` is a natural place for "sleep PC after streaming" (e.g. a delayed sleep), entirely PC-side, no
  pcctl change — exact undo trigger (app quit vs. client disconnect) **unverified**.

## 6. Windows side: SSH forced command vs. a small agent

- Key file location: standard user → `C:\Users\<user>\.ssh\authorized_keys`; **members of Administrators →
  `%ProgramData%\ssh\administrators_authorized_keys` instead** (default `Match Group administrators`), whose ACL
  must be only SYSTEM + Administrators (`icacls … /inheritance:r /grant "Administrators:F" /grant "SYSTEM:F"`;
  use SID `*S-1-5-32-544` on non-English Windows)
  ([key management](https://learn.microsoft.com/en-us/windows-server/administration/openssh/openssh_keymanagement),
  [server config](https://learn.microsoft.com/en-us/windows-server/administration/openssh/openssh-server-configuration)).
- Key-auth sessions have **no user credentials** (no outbound auth as the user); auth methods are only `password`
  and `publickey`; `AuthorizedKeysCommand`, `PermitUserEnvironment`, `StrictModes`, `PermitTunnel`, `AcceptEnv`,
  etc. are unsupported; `AllowUsers`/`Match` names must be lowercase; default shell is `cmd.exe` unless
  `HKLM\SOFTWARE\OpenSSH\DefaultShell` is set (same two pages).
- `command=`/`ForceCommand` work, with history: `SSH_ORIGINAL_COMMAND` missing (fixed 2016,
  [#243](https://github.com/PowerShell/Win32-OpenSSH/issues/243)); not updated for a second command in the same
  session (**open**, [#1417](https://github.com/PowerShell/Win32-OpenSSH/issues/1417)); cert `force-command`
  ignored for PTY sessions (closed 2021, [#1408](https://github.com/PowerShell/Win32-OpenSSH/issues/1408)).
- Privileges: "Shut down the system" (`SeShutdownPrivilege`, also needed for hibernation) defaults to
  Administrators, Backup Operators, **Users** on client Windows; it's for locally logged-on users and differs from
  "Force shutdown from a remote system"
  ([policy doc](https://learn.microsoft.com/en-us/previous-versions/windows/it-pro/windows-10/security/threat-protection/security-policy-settings/shut-down-the-system)).
- Agent route: Rust Windows service via [windows-service](https://github.com/mullvad/windows-service-rs) 0.8.1
  (2026-05-08, crates.io).

### Implications for pcctl

- Current design (non-admin `pcpower`, key file in `C:\ProgramData\pcctl\authorized_keys` via `Match User`,
  admin-only ACL, forced PowerShell dispatcher) matches the documented rules; keep `pcpower` out of Administrators
  or its key silently moves to `administrators_authorized_keys`.
- One `ssh` invocation per verb sidesteps #1417 (multi-command sessions).
- A Windows agent buys status push / richer telemetry, but adds a service to build, sign, update — and while the PC
  sleeps it's as unreachable as sshd. SSH remains the "zero new PC software" option.
- Whether an SSH (network-type) logon holds `SeShutdownPrivilege` for a Users member is **unverified** —
  empirical check: `pcpower.ps1 status` could print `whoami /priv`.

## 7. Power-state ground truth (front-panel LED)

From Intel's *Front Panel I/O Connectivity Design Guide*, doc 600569 rev 1.1, July 2018 (Intel-authored; fetched
from a [third-party mirror](https://cdn.hackaday.io/files/1626526958903168/600569-fpio-dg-rev1p1.pdf) — no
intel.com copy found):

- 2×5 header, Table 2-4: pins **2 and 4 "FP PWR/SLP — MSG LED pull-up (330 ohm) to +5 V"**; pin 1 HDD LED pull-up
  330 Ω to +5 V; pin 6 `PWR_SW_P` 10 kΩ pull-up to +5 V, pin 8 `PWR_SW_N` 100 Ω to GND; pin 7 `RST_SW_P` 1 kΩ to
  +5 V, pin 5 `RST_SW_N` 100 Ω to GND.
- Power switch: close for **≥ 50 ms** (debounce); after an on/off signal, **≥ 2 s** before the next is recognised.
- Single-colour LED (Table 2-1): Off = S1/S3/S5; steady = running S0; blinking = running/message waiting.
  Dual-colour (Table 2-2): off = S5, green = S0, blinking green = S0 + message waiting, yellow = S1/S3 sleeping.
- Caution: front-panel +5 V is not overcurrent protected; don't power external devices from it.
- BCM2835 default pulls: GPIO0–8 pull **High**, GPIO9–27 pull **Low** after power-down
  ([BCM2835 peripherals, alt-function table](https://datasheets.raspberrypi.com/bcm2835/bcm2835-peripherals.pdf))
  — primary support for the repo's BCM 9–27 rule.

### Implications for pcctl

- Driving an optocoupler's LED straight from pins 2/4 is inside the header's design envelope (it's built to drive
  an LED through its own 330 Ω pull-up); the Pi side sees only the opto transistor with a 3.3 V pull — no 5 V
  reaches the GPIO. Both pins are specified as pull-ups, i.e. polarity can reverse on dual-colour boards → an
  AC-input (bidirectional) opto avoids guessing (design inference).
- `PowerLed::is_lit` takes one instantaneous sample. Blink states exist in the spec (and vendors often blink in
  sleep — **unverified**, board-specific) → sample over ~2 s and report `on|off|blinking`.
- `press_ms` must stay ≥ 50 ms, and a cooldown ≥ 2 s between presses is spec-backed — worth asserting in config
  validation.

---

## Unverified / open

1. Whether serve renews its own certs automatically (the HTTPS page says renewal is your job only for plain
   `tailscale cert`; serve's renewal behaviour not stated on the pages read).
2. "Not populated for tagged devices" — the Serve KB doesn't say if that means tagged *source* devices only; confirm
   on-device with the Pi tagged and the phone user-owned.
3. tailscaled version shipped for Pi OS (need ≥ 1.92 for `Tailscale-App-Capabilities`); `tailscale version` on the Pi.
4. iOS Shortcuts "Get Contents of URL" custom headers — not in the Apple page read; confirm on-device.
5. Android Chrome "Add to Home screen" for non-installable (http) sites — behaviour not checked.
6. Moonlight unicast WoL through a Tailscale subnet router on the Pi (ARP for a sleeping PC, NIC ARP offload).
7. Sunshine `undo` trigger: app exit vs. client disconnect vs. session timeout.
8. `SeShutdownPrivilege` / hibernate for a Users-group account in a Win32-OpenSSH session.
9. Raspberry Pi GPIO "3.3 V, not 5 V tolerant" — raspberrypi.com docs were behind a Cloudflare challenge this
   session; not re-verified from a primary page (only the BCM2835 pull defaults were).
10. Binary-size impact of every §2 option — nothing published; must be measured with this repo's release profile.
11. Intel FPIO guide was read from a non-Intel mirror; board vendors may deviate (sleep blink, pin polarity).
