# Handoff — brainstorm a better pcctl

Prepared 2026-09-25. Goal of next session: **brainstorm, not implement** — cleaner/better pcctl across
software choices, ideas, usability, DX, UX. Verify every claim below against code before building on it.

## What pcctl is (as of commit 33dff8d)

Rust CLI + HTTP daemon on a Pi Zero 2 W that controls a Windows gaming PC's power:
- **wake** — WoL magic packets sprayed over broadcasts×ports×bursts (`crates/net/src/wol.rs`), then TCP-probe
  until up (`crates/net/src/probe.rs`).
- **sleep / shutdown** — SSH forced command into restricted `pcpower` Windows account running
  `provision/pc/windows/pcpower.ps1` (accepts only sleep|hibernate|shutdown|status).
- **hardware fallback** — GPIO → optocoupler across PC front-panel `PWR_SW`/`RESET_SW` (press / force-off /
  reset), behind `gpio` feature (`apps/pcctl/src/hardware.rs`, `crates/devices/src/powerswitch.rs`).
- CLI (`main.rs`) and HTTP (`http.rs`, hand-rolled std `TcpListener`, thread-per-conn, 16-conn cap, ~8 routes)
  share `control.rs`; process-wide gate = one power op at a time; cooldown on physical presses.
- Auth: bearer token / `?token=`, constant-time compare; refuses non-loopback bind without `API_TOKEN`.
- Config: runtime `.env` via `crates/config` (`appconfig`), `ENV_FILE=/home/zero/pcctl.env` in systemd.
- Remote reach: Tailscale on Pi + PC + phone (manual). UI = whatever `http.rs` serves / curl.

## Known friction (from 2026-09-24 review)

- Setup ~3.5/5: BIOS WoL/ErP (manual, #1 failure), wired Ethernet, DHCP reservation, Tailscale ×3, API token
  generation, copy `.env` lines printed by `Setup-RemotePower.ps1` to the Pi by hand.
- Hand-rolled HTTP parsing (~250 lines) = maintenance cost as API grows.
- Two-machine setup has no single orchestrator (Pi side now has `provision/bootstrap.ps1`; PC side separate).
- Child-process timeout = 50 ms `try_wait` poll loop (fine, unglamorous).

## Brainstorm prompts (open questions, no decisions yet)

- **UX:** phone-first PWA? home-screen shortcut? iOS Shortcuts/Android tiles? Home Assistant integration
  (MQTT / HA discovery) instead of own UI? Status push (PC up/down) vs polling?
- **Software:** keep std-only HTTP or adopt a tiny framework (tiny_http / axum w/ size cost on Zero 2)?
  Replace SSH-into-Windows with a small agent on the PC (Rust service, mTLS/Tailscale-auth) — or keep SSH
  (zero new PC software)? Use Tailscale identity (tsnet / `tailscale serve`, whois) instead of bearer tokens?
- **Ideas:** scheduled wake/sleep, wake-on-demand from Steam/Moonlight/Sunshine, clapper → pcctl API instead of
  separate WoL path, power-LED sense as ground-truth state, Wake reliability metrics.
- **DX:** one command to provision both PC and Pi; auto-transfer PC-generated `.env` block; e2e test with a
  fake PC (probe listener + fake ssh); CLI discoverability (`pcctl config`, `pcctl doctor`?).
- **Scope:** what should *not* be pcctl's job?

## Read first

`apps/pcctl/README.md`, `docs/remote-pc-setup.md`, `docs/remote-pc-usage.md`, `apps/pcctl/src/{control,http}.rs`,
`provision/pc/windows/{Setup-RemotePower,pcpower}.ps1`, `AGENTS.md` (invariants: loopback/token rule, one power
op at a time, GPIO pins BCM 9–27).

## Suggested skills

`grilling` (stress-test ideas), `research` (Tailscale serve/tsnet auth, HA/MQTT, Sunshine hooks — primary
sources), `prototype` (UI/API shape), `codebase-design` (seams: control core vs transports).
