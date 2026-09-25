# pcctl

Remote power control for the PC, from the Pi. One binary that wakes the machine, tells you what state it's in, and
puts it back to sleep — as a CLI, or as an HTTP API plus an installable phone page, reached over Tailscale.

> The Pi is on the PC's LAN segment permanently and costs about a watt. That's the whole trick: a VPN can reach your
> flat, but only something already on the wire can put a layer-2 magic packet on it.

The design reasoning — power states, Fast Startup, why sleep beats shutdown, how to reach the Pi from outside — is in
[`docs/remote-pc-setup.md`](../../docs/remote-pc-setup.md).

## Commands

```sh
pcctl status            # running / asleep / off / unresponsive / down
pcctl wake              # send the magic packet
pcctl wake --wait       # …and block until the PC answers (or WAKE_TIMEOUT_SECS)
pcctl sleep             # run SLEEP_COMMAND on the PC (SSH, forced command)
pcctl shutdown          # run SHUTDOWN_COMMAND on the PC
pcctl press             # tap the front-panel power switch through the GPIO
pcctl force-off --yes   # hold it past the ATX cut-off — loses unsaved work
pcctl reset --yes       # pulse the front-panel reset switch
pcctl serve             # HTTP control API + phone page (both listeners)
pcctl config            # print the loaded configuration
```

Exit status is 0 on success, 1 on failure — usable straight from a shell script or a systemd timer. `--config
<path>` may go anywhere on the command line.

### Power states

`status` combines a TCP probe on `PC_PROBE_PORT` with the front-panel power LED, if one is wired, sampled for
`POWER_LED_SAMPLE_MS` so a blink isn't mistaken for a steady state. The five states are defined in
[`CONTEXT.md`](../../CONTEXT.md):

| Probe | LED (`POWER_LED_SLEEP=blink`) | LED (`=dark`, the default) | No LED |
|---|---|---|---|
| answers | running | running | running |
| silent, LED steady | unresponsive | unresponsive | — |
| silent, LED blinking | asleep | unresponsive | — |
| silent, LED dark | off | down | — |
| silent | — | — | down |

`POWER_LED_SLEEP` records what *your* board's LED does in sleep. Intel's front-panel spec has a single-colour LED
go dark in S3 and blink only while running with a message waiting, so on such a board dark can't separate asleep
from off.

Only one power operation runs at a time, process-wide. Two clients pressing *sleep* and *wake* in the same second would
otherwise race and leave the PC in a state neither of them asked for; the loser gets a clear "already running" instead.

### The hardware verbs

`press` / `force-off` / `reset` close a contact across the motherboard's front-panel header through an optocoupler —
the escape hatch for when Wake-on-LAN can't help at all. They need `POWER_SW_GPIO_PIN` (and/or `RESET_SW_GPIO_PIN`)
wired and set, on a **BCM pin between 9 and 27**: pins 0–8 boot with a pull-up that would hold the button down for the
first ~20 s after the Pi powers on, so `pcctl` refuses them. Wiring and the rest of the safety rules are in
[`devices`](../../crates/devices/README.md#the-front-panel-switch--read-this-before-wiring-it).

A short `press` is the ACPI power event — the case button — so it needs no confirmation. `force-off` and `reset` cut
power under the OS and require `--yes` (CLI) or `confirm=<verb>` (API).

## HTTP API

```
GET  /                       the phone page (static; installable as an app)
GET  /manifest.webmanifest   PWA manifest, + /icon.svg, /icon-192.png, /icon-512.png
GET  /status                 {"ok":true,"message":"running — …","state":"running","hardware":false,…}
GET  /wake[?wait=1]          also POST; wait=1 blocks until running (or WAKE_TIMEOUT_SECS)
POST /sleep
POST /shutdown
POST /press                  tap the front-panel power switch
POST /force-off?confirm=force-off
POST /reset?confirm=reset
```

`state` is one of the five power states, or `null` when the verb didn't observe one (e.g. a wake without
`wait`). A failed verb answers **502** with `"ok":false`.

`/sleep` and `/shutdown` are POST-only on purpose — a GET that changes power state is one browser prefetch away
from an accidental shutdown. `/wake` is idempotent, so it also takes GET for clients that can only open a URL.
The page and its icons are public (they carry no data; everything shown comes from `/status`); every other route
needs auth.

### Two listeners, two kinds of caller

Which socket a request arrived on decides how it's authenticated — something no client can forge.

| Listener | Key | For | Auth |
|---|---|---|---|
| **Local** | `LISTEN_ADDR` (default `127.0.0.1:8080`) | programs on the Pi: clapper, timers, a shell | none on loopback; `API_TOKEN` bearer if bound elsewhere |
| **Tailnet** | `TAILNET_LISTEN_ADDR` (e.g. `127.0.0.1:8081`) | people: phone, laptop — via `tailscale serve` | the `Tailscale-User-Login` header must be on `ALLOWED_USERS` |

`tailscale serve --bg http://127.0.0.1:8081` puts the tailnet listener at `https://<pi>.<tailnet>.ts.net` with a
real certificate, adds the caller's login to each request and strips any copy a client tried to send. A request
without a login (a tagged device, Funnel) gets **401**; a login not on the list gets **403**. Why this and not a
bearer token: [ADR 0001](../../docs/adr/0001-tailscale-identity-auth.md).

**Refused at startup:** a non-loopback `LISTEN_ADDR` without `API_TOKEN`; a non-loopback `TAILNET_LISTEN_ADDR`
(anyone reaching it directly could forge the header); a `TAILNET_LISTEN_ADDR` with an empty `ALLOWED_USERS`. There
are no cookies, but the Tailscale login *is* ambient — serve attaches it to anything the phone sends — so any API
request a browser marks as cross-site (`Sec-Fetch-Site`, or a foreign `Origin`) gets **403** before auth; a hostile
page can't fire `/shutdown` from another tab. The page and icons are public on both listeners (they carry no data).
Connection threads are capped across both listeners, so a client that opens sockets and never speaks can't walk the
Pi into swap.

```sh
curl https://<pi>.<tailnet>.ts.net/status                 # from any allowed tailnet device
ssh zero@<pi> curl -s -X POST 127.0.0.1:8080/wake         # a local caller
```

### Moonlight

Moonlight has no hook for pcctl: it sends its own magic packets, which reach the PC on the home LAN but not from
away. Remotely, wake from the phone page first. See
[usage, Part 3](../../docs/remote-pc-usage.md#part-3--every-way-to-trigger-a-wake).

## Setup

End to end — what to install on the PC, the Pi, the phone, in order — is
[`docs/remote-pc-setup.md`](../../docs/remote-pc-setup.md). In short: provision with `INSTALL_PCCTL="yes"` (that
also generates `~/.ssh/id_pcctl` on the Pi), run `Setup-RemotePower.ps1 -PublicKey` on the PC, paste the lines it
prints into `.env`, `make env BIN=pcctl`, then `tailscale serve` on the Pi.

## `.env` reference

Read at startup, not baked in — see [`crates/config`](../../crates/config/README.md) for the file-lookup order
and precedence. No rebuild needed after an edit, just a restart (or `systemctl restart pcctl`).

| Key                                        | Meaning                                                              |
|--------------------------------------------|----------------------------------------------------------------------|
| `PC_MAC`                                   | MAC of the PC's **wired** NIC. `getmac /v` on Windows.               |
| `PC_HOST` / `PC_PROBE_PORT`                | Where to probe to decide "running". 22 SSH, 3389 RDP, 47989 Sunshine.|
| `WOL_BROADCASTS`                           | Comma list, subnet-directed first (`192.168.1.255`).                 |
| `WOL_PORTS`                                | Usually `9,7`.                                                       |
| `WOL_REPEAT`                               | Bursts per wake. ≥3 over Wi-Fi — broadcast frames aren't acked.      |
| `WOL_BIND`                                 | Local IP to send from; pins the interface if the Pi is multi-homed.  |
| `SLEEP_COMMAND` / `SHUTDOWN_COMMAND`       | Shell lines. Empty disables the verb.                                |
| `COMMAND_TIMEOUT_SECS`                     | The command is killed after this.                                    |
| `POWER_SW_GPIO_PIN` / `RESET_SW_GPIO_PIN`  | Front-panel switch pins. `0` = not wired. **Must be 9–27.**          |
| `POWER_LED_GPIO_PIN` / `POWER_LED_INVERT`  | Read the PC's power LED back. `0` = not wired.                       |
| `POWER_LED_SLEEP`                          | `dark` / `blink` — what this board's LED does in sleep.              |
| `POWER_LED_SAMPLE_MS`                      | How long one LED reading watches the pin (default 2000).             |
| `PRESS_MS` / `FORCE_OFF_MS` / `RESET_MS`   | Pulse lengths. ~250 ms taps; ~6 s is the ATX hard cut.               |
| `PRESS_COOLDOWN_SECS`                      | Minimum gap between actuations, so nothing can power-cycle in a loop.|
| `LISTEN_ADDR`                              | Local listener. Keep `127.0.0.1:8080`.                               |
| `API_TOKEN`                                | Only for a non-loopback `LISTEN_ADDR`. `openssl rand -hex 32`.       |
| `TAILNET_LISTEN_ADDR`                      | Loopback target of `tailscale serve`. Empty = off.                   |
| `ALLOWED_USERS`                            | Comma list of Tailscale logins. Required with the tailnet listener.  |
| `WAKE_TIMEOUT_SECS`                        | How long `--wait` polls. S3 wakes in seconds; S5 can take a minute.  |

`.env` is **gitignored** (it holds the real MAC and logins); `.env.example` is the template.

## Notes

- Pure std apart from the optional GPIO driver, so it cross-compiles to the Zero 2 with nothing but a linker, and the
  HTTP server is a few hundred lines of `TcpListener` and threads. TLS is `tailscale serve`'s job, not ours.
- The phone page's icons are committed PNGs rendered by `assets/make_icons.py` (pure-stdlib Python); re-run it only
  if the design changes.
- The front-panel switch lives behind the default-on **`gpio` feature**. Build with `--no-default-features` on a
  Windows/macOS host — `rppal` is Linux-only — and the hardware verbs compile to a clear "not built in" message while
  everything else works unchanged.
- Magic packets and the TCP probe live in the shared [`net`](../../crates/net/README.md) crate, which is unit-tested on
  any host (`cargo test -p net`).
- Without the `gpio` feature there's no hardware dependency at all, so `pcctl` builds and runs on your laptop — handy
  for testing before it ever reaches the Pi.
- How to actually drive all this day to day — the phone app, Moonlight, RDP, physical buttons — is in
  [`docs/remote-pc-usage.md`](../../docs/remote-pc-usage.md).
