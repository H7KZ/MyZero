# Using the remote PC: day to day

[`remote-pc-setup.md`](remote-pc-setup.md) is the one-time build — what to install on which machine, step by step.
This one is what to press once it's all working, and what to do when it isn't.

## What the state means

The phone app and `pcctl status` report one of five states:

| State | Means | What to do |
|---|---|---|
| **running** | The PC answers on its probe port | Connect — Moonlight or RDP |
| **asleep** | Silent, power LED blinking *(needs the LED wired, `POWER_LED_SLEEP=blink`)* | Wake |
| **off** | Silent, power LED dark *(same condition)* | Wake — works if wake-from-shutdown does |
| **down** | Silent, and the Pi can't tell asleep from off (no LED wired, or the board's LED is dark in sleep) | Wake |
| **unresponsive** | Silent, but the power LED says it's powered (steady; or blinking, on a board whose LED is dark in sleep) — booting, or hung | Wait a minute; then `press`, then `force-off` |

---

## Part 1 — Pick your screen tool

Two good tools, good at different things. Install both.

| What you're doing | Use |
|---|---|
| Terminal, editor, browser, compiling | **RDP** |
| Anything with a 3D viewport, games, video/colour work | **Moonlight** |
| Reading docs on hotel Wi-Fi, checking a long job | **RDP** |

### RDP — for work

Built into Windows 11 **Pro** (`Settings → System → Remote Desktop → On`); Home doesn't have the host side, the
one edition difference that matters here. It's not primarily a video stream — it's a *drawing protocol* that ships
instructions ("draw this string, here") and falls back to video encoding only where the picture genuinely changes
every frame. That's why text stays sharp and bandwidth is a fraction of a stream, and equally why a 3D viewport
falls apart on it. Modern RDP uses the GPU encoder (AVC444) when it decides video is the better fit.

Connect to the PC's **tailnet address** (`100.x.y.z`), not its LAN address, so the same shortcut works at home and
away. Clients: `mstsc` on Windows, **Windows App** on macOS/iOS/Android, FreeRDP or Remmina on Linux.

> On Windows 11 Home, skip RDP and use Moonlight for everything, or add [RustDesk](https://rustdesk.com/)
> (self-hostable) — don't buy a Pro upgrade just for this until you've confirmed Moonlight alone isn't enough.

### Sunshine + Moonlight — for anything with pixels that move

**Sunshine** (open-source successor to NVIDIA GameStream) runs on the PC, captures the screen, and hands frames
straight to the GPU's hardware encoder (NVENC/AMF/QuickSync) — dedicated silicon, so encoding costs almost no
frame rate. **Moonlight** runs on whatever you're sitting at and decodes in hardware too. Nothing touches a
general-purpose software codec, which is why the latency lands around 15–30 ms instead of 100+.

Install the Sunshine `.msi` on the PC — it registers as a Windows service, up before login and surviving reboots.
Install Moonlight from [moonlight-stream.org](https://moonlight-stream.org/) everywhere else. **Pair on the LAN
first**, then move to the tailnet — debugging pairing and NAT traversal at the same time is twice the work. Web
UI is `https://localhost:47990` on the PC; pairing is a PIN typed there.

Worth changing from the defaults, in order of impact:

| Setting | Set to | Why |
|---|---|---|
| Bitrate | ~20–30 Mbps for 1080p60 | Your home *upload* is the ceiling — test it first |
| Resolution/FPS | Match the client's screen | Streaming 4K to a 1080p laptop wastes the uplink |
| Codec | HEVC (or AV1 on recent GPUs) | Same quality, less bandwidth than H.264 |
| V-Sync | Off, in Moonlight | Adds a frame of latency for no benefit on a stream |

**Ports, for information only — you forward none of these on a tailnet:** web UI 47990; streaming TCP 47984,
47989, 48010, UDP 47998–48000, 48002, 48010, mDNS 5353.

**What not to bother with:** TeamViewer/AnyDesk/Chrome Remote Desktop feel like remote *support* tools, wrong for
a daily driver. Parsec is genuinely good and easier to set up than Sunshine, but closed-source with a paid tier.

---

## Part 2 — Game controllers

Plug the controller into the **client** (the laptop you're sitting at), never the gaming PC. Moonlight captures
the pad locally and sends inputs upstream; Sunshine recreates it on the PC as a virtual Xbox controller.

- Up to 4 controllers at once, mappings for most common pads built in.
- Windows needs the **ViGEmBus** driver. Sunshine bundled it with its installer until May 2026; if a controller
  that used to work stops being recognised after an update, grab it from Sunshine's Troubleshooting page.
- Bluetooth pads add client-side latency. For twitchy games, a cable is free responsiveness.

---

## Part 3 — Every way to trigger a wake

pcctl is one HTTPS address on the tailnet — `https://<pi>.<tailnet>.ts.net` — so anything on the tailnet that can
make an HTTP request is a power button, and needs no password: `tailscale serve` tells pcctl who is asking.

| Trigger | Hardware | Effort | Notes |
|---|---|---|---|
| **Phone app** (installed from Chrome) | none | 2 min | **Start here.** Shows the state; Wake / Sleep / Shut down. [Setup step 9](remote-pc-setup.md#step-9--the-phone-button--on-the-phone-samsung--android-chrome) |
| Android quick-settings tile | none | 5 min | [HTTP Shortcuts](https://http-shortcuts.rmy.ch/) → `POST …/wake` |
| The same page on the laptop | none | 1 min | Bookmark `https://<pi>.<tailnet>.ts.net` |
| Clap | KY-038 (already in this repo) | done | [`apps/clapper`](../apps/clapper/README.md) — asks pcctl on the Pi |
| A real button on the Pi | button + 2 wires | 10 min | `devices::button` — a desk button, wired |
| Stream Deck key | Stream Deck | 5 min | Its "Website" action opening `…/wake` (the computer must be on the tailnet) |
| A timer | none | 5 min | systemd timer on the Pi running `pcctl wake` / `pcctl sleep` |

`/wake` accepts GET as well as POST, so a plain "open this URL" action works. Everything else that changes power
state is POST-only.

### Moonlight's own wake — LAN only

Moonlight has no pcctl integration — it sends **its own** magic packets (UDP, to the host's last known addresses
and the local broadcast) when you start a stream to a sleeping PC. On the **home LAN** that just works, provided
the PC was paired there and step 1 of the setup is done. **Away from home it can't**: the sleeping PC is
not on the tailnet, and Moonlight's packets never reach its wire. Away, tap **Wake** in the phone app first, then
start the stream.

### And when the network can't help at all

The [front-panel switch](../crates/devices/README.md#the-front-panel-switch--read-this-before-wiring-it) is the
bottom of the stack: `pcctl press` closes the `PWR_SW` contact through an optocoupler, exactly as if you'd walked
over and pressed the case button. Works when the NIC is dead, WoL was never supported, or Windows is hung.
`pcctl force-off --yes` is the 6-second hard cut.

---

## Part 4 — A day in the life

**Morning, working from a café.** Phone app → Wake. By the time the laptop lid is up, the state reads `running`.
RDP to `100.x.y.z`. Everything is where you left it — asleep, not off. Close the lid; the idle timeout sleeps the
PC by itself.

**Evening, games on the sofa.** Same LAN, so Moonlight → *start streaming* wakes the PC on its own. Controller
plugged into the laptop. Quit; press *Sleep* in the phone app, or let the timeout handle it.

**Away for a week.** `pcctl shutdown` before leaving — a real S5 shutdown saves a few kWh over a week of sleeping.
To wake it again you'll need wake-from-S5 working (BIOS ErP disabled), or the front-panel switch, which doesn't
care either way.

**Something's wrong.** The state reads `unresponsive` (silent, but the power LED is on) → it's hung, not off. `pcctl press` asks
Windows politely; `pcctl force-off --yes` if it's not listening. Then `pcctl wake`.

Closing the loop so you rarely send a manual sleep at all — set a Windows sleep timeout on AC:

```powershell
powercfg /change standby-timeout-ac 30
```

One wrinkle: on Windows 11 the idle timer follows **console** input, and activity inside an RDP-only session
doesn't always reset it, so an RDP-only session can put the machine to sleep out from under you. Streaming with
Sunshine (which drives the real console session) doesn't have this problem; PowerToys **Awake** holds the machine
up for an RDP session without touching the power plan.

---

## Part 5 — Details you'll hit in week one

**Audio** — Sunshine streams the PC's audio to the client and mutes the host speakers while streaming. RDP
redirects audio too. Microphone-in isn't Sunshine's strong suit; use a local app for calls.

**Files** — the honest answer is *don't move files, work on the PC*. When you must: a plain Windows share
(`\\100.x.y.z\...`) over the tailnet, or [Syncthing](https://syncthing.net/) for a folder on both machines. Both
beat dragging files through a remote-desktop clipboard.

**Multi-monitor** — Moonlight streams one display at a time. Set a single-display profile for streaming, or add a
virtual display driver so the stream gets its own correctly-sized screen.

**No monitor attached** — Windows' screen capture needs something for the GPU to drive. Buy an HDMI dummy plug
(~$8) or use a virtual display driver; without one you get a 640×480 phantom desktop.

**Clipboard** — RDP shares it by default; Moonlight doesn't. A real papercut, and the main reason to keep RDP
around for text work.

**HDR** — Sunshine supports it; more trouble than it's worth over a stream until everything else is solid.

---

## Part 6 — Making it feel fast

In order of how much each one matters:

1. **`tailscale status` must say `direct`, not `relay`.** A DERP relay caps you around 5 Mbps and no setting fixes
   that. Forward **UDP 41641** to the PC if stuck relayed.
2. **Know your home upload.** It's the hard ceiling — 1080p60 wants ~20–30 Mbps; on a 10 Mbps uplink, 1080p30 or
   720p60 feels better than a stuttering 1080p60.
3. **Wire what you can.** The PC on Ethernet is non-negotiable anyway (WoL needs it). The laptop on 5 GHz Wi-Fi or
   Ethernet — 2.4 GHz adds jitter you can feel.
4. Match resolution to the client screen; prefer HEVC/AV1 over H.264; turn off Moonlight's V-Sync and cap the
   game's frame rate to the stream's so the encoder isn't fighting a 300 fps game.

What "good" feels like: on a LAN, indistinguishable from sitting at the machine. Over a decent home uplink with a
direct connection: obviously remote for twitch shooters, fine for everything else.

---

## Troubleshooting

A triage order, cheapest test first:

1. **Is the link light on when the PC is off?** Dark = the NIC has no standby power — ErP/EuP in the BIOS, the
   PSU switch, or a USB NIC. No software fixes this.
2. **`pcctl config`** — is the MAC the *wired* NIC's, and the broadcast address your actual subnet?
3. **Works from the Pi's shell but not the phone?** It's reach or auth, not WoL. `tailscale serve status` on the
   Pi must show `127.0.0.1:8081`; a **401** means the request carried no Tailscale login (phone signed out, or a
   tagged device); a **403** names the login that isn't on `ALLOWED_USERS`. `make logs BIN=pcctl` shows every
   request with the login it came from.
4. **Works from a wired laptop but not the Pi?** Wi-Fi broadcast bridging — see the Wi-Fi Pi caveat in the setup
   doc. Try `WOL_BROADCASTS=192.168.1.255` only, raise `WOL_REPEAT`, check AP isolation.
5. **Wakes from sleep but not shutdown?** Expected — Fast Startup. Sleep instead, or explicitly hibernate.
6. **Worked yesterday, not today?** A power cut or BIOS update resets the WoL toggle on many boards.
7. **Watch the wire.** On the Pi: `sudo tcpdump -i wlan0 -n 'udp port 9 or udp port 7'` while sending, to confirm
   the packet leaves. The same filter on another wired machine confirms it arrives.

| Symptom | Cause and fix |
|---|---|
| Wake works, but the stream shows a lock screen | A service can't capture a desktop with no session — sleep instead of shutting down, or enable auto-login |
| Desktop resolution is tiny / icons rearranged | No monitor attached — HDMI dummy plug or a virtual display driver |
| PC falls asleep while you're using RDP | Windows 11's idle timer follows the console, not the RDP session — PowerToys Awake, or raise the timeout |
| Sunshine won't stream while RDP is connected | Expected — RDP takes over the console session; sign out of RDP first |
| Controller stopped working after a Sunshine update | ViGEmBus is no longer bundled — install it from Sunshine's Troubleshooting page |
| Stream collapses to a slideshow | Almost always a fall back to a DERP relay — check `tailscale status` |
| Everything works at home, nothing away | Tailscale isn't connected on the client, or you used the LAN IP instead of `100.x` / `ts.net` |
| Moonlight wakes the PC at home, not away | Expected — Moonlight's own WoL only works on the LAN. Wake from the phone app first |
| State is always `down`, never `asleep`/`off` | No power LED wired, or `POWER_LED_SLEEP=dark` (the board's LED goes out in sleep) — see setup, *Power LED* |

The fallback that always works, when nothing above helps:

```sh
pcctl press               # ~250 ms — the ACPI power event
pcctl force-off --yes     # ~6 s — the ATX hard cut
pcctl reset --yes         # the reset header
```

---

## The shortest path that actually works

The full walkthrough is [`remote-pc-setup.md`](remote-pc-setup.md); compressed:

1. **BIOS**: Wake-on-LAN on, ErP off. Confirm the Ethernet LED stays lit with the PC off.
2. **Pi**: pcctl installed by the provisioner; **PC**: `Setup-RemotePower.ps1 -PublicKey …`.
3. **`.env`**: paste the PC script's lines, set `ALLOWED_USERS` to your Tailscale login, `make env BIN=pcctl`.
4. **Verify on the LAN first**: `pcctl status` → `pcctl sleep` → `pcctl wake --wait`. Don't move on until boring.
5. **Tailscale** on Pi, PC, phone, laptop; HTTPS on in the admin console; `sudo tailscale serve --bg
   http://127.0.0.1:8081` on the Pi.
6. **Phone**: open the `ts.net` address in Chrome → *Add to home screen*.

Then set `powercfg /change standby-timeout-ac 30` and stop thinking about it — the machine sleeps when you walk
away and wakes when you ask, and the only thing running around the clock is a Pi drawing about a watt.

**"Do I need to forward ports?"** No — not for Sunshine, RDP, SSH, or Wake-on-LAN. The one exception: Tailscale
stuck on `relay` — forward UDP 41641. That's an optimisation, not a requirement.

**"Which address do I use?"** Always the tailnet ones, even at home — one bookmark, nothing to change when you
leave the flat: the PC's `100.x.y.z` for RDP/Moonlight, and `https://<pi>.<tailnet>.ts.net` for pcctl.
