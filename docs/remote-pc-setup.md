# Remote PC control: one-time setup

The desktop at home is the fast machine, the laptop and phone are what you carry, and the Pi is the always-on scrap
of hardware that bridges them. GeForce NOW, but the datacentre is your living room.

This is the *setup* doc: every step, once, in order, each one checked before the next. Day-to-day use and
troubleshooting are in [`remote-pc-usage.md`](remote-pc-usage.md). The words used for the PC's states (Running,
Asleep, Off, Unresponsive, Down) are defined in [`CONTEXT.md`](../CONTEXT.md).

## What goes where

| Machine | Install | Configure |
|---|---|---|
| **Gaming PC** (Windows) | Tailscale · Sunshine · OpenSSH Server + a `pcpower` account (the setup script does this) | BIOS: Wake-on-LAN on, ErP off · `Setup-RemotePower.ps1` · sleep timeout |
| **Pi Zero 2** | Raspberry Pi OS (via `provision/`) · `pcctl` · Tailscale · optionally `clapper` | `~/pcctl.env` · `tailscale serve` |
| **Dev machine** (can be the gaming PC itself) | Rust + `cross` + Docker · this repo | builds the binaries · holds `apps/pcctl/.env` and ships it |
| **Phone** (Android) | Tailscale · the pcctl web app (installed from Chrome) · Moonlight · optionally HTTP Shortcuts | signed in to Tailscale with a login on `ALLOWED_USERS` |
| **Laptop** | Tailscale · Moonlight · an RDP client | nothing |
| **Router** | nothing | DHCP reservation for the PC |
| **Tailscale admin console** | nothing | MagicDNS + HTTPS certificates on · MFA on your account |

**Nothing is port-forwarded.** Everything remote goes over Tailscale.

## How the pieces fit

```
REACH   how packets get to your flat at all          → Tailscale
POWER   turning the PC on and off                    → pcctl + OpenSSH (+ GPIO)
SCREEN  seeing and using the desktop                  → Sunshine/Moonlight, or RDP
```

The three layers are independent. POWER works on the LAN before Tailscale exists, REACH can be tested alone, and
SCREEN comes last. When something breaks you know which layer to look at.

```
phone ──Tailscale (HTTPS)──▶ Pi: tailscale serve ──▶ pcctl ──magic packet──▶ PC
                                                        └──ssh forced command──▶ sleep / shutdown
laptop ──────────────────────Tailscale──────────────────────────────▶ PC (Moonlight / RDP)
```

`pcctl` has two doors. `tailscale serve` gives the Pi a real HTTPS address, `https://<pi>.<tailnet>.ts.net`, and
forwards requests to pcctl's **tailnet listener** with your Tailscale login attached. So there's no token to type,
and only logins you list get in. The **local listener** on `127.0.0.1` is for programs on the Pi itself, like
clapper or a timer. The reasoning is in [ADR 0001](adr/0001-tailscale-identity-auth.md).

---

## Before you start

- A desktop with the **motherboard's own Ethernet port** wired to the router. Wi-Fi WoL is unreliable, and a USB
  NIC loses power when the PC is off.
- A Pi Zero 2 W already provisioned and reachable over SSH. Do [getting-started](getting-started.md) steps 1–3
  first: flash, provision, toolchain.
- A Tailscale account, with MFA on. It becomes the master key to everything below.

---

## Step 1 — PC firmware · *on the PC, in the BIOS/UEFI*

No script can reach these settings.

- Enable **wake from PCI-E/network device**. It's labelled `Wake on LAN`, `Resume by PCI-E Device`, `Power On By
  PCIE/PCI` or `PME Event Wake`, depending on the board.
- **Disable ErP/EuP** (standby-power compliance). ErP cuts the standby rail and kills WoL from shutdown outright.

**Check:** shut the PC down. The Ethernet port's link LED stays lit. If it goes dark, the NIC has no standby
power and nothing later in this doc can fix that.

## Step 2 — Router · *in the router's admin page*

Give the PC a **DHCP reservation** so its LAN IP never moves; `PC_HOST` depends on it. If the Pi is on Wi-Fi,
also turn off **AP/client isolation**, and keep the Pi off any guest SSID.

**Check:** the reservation is listed, and the PC has that IP after a reboot (`ipconfig`).

## Step 3 — Put pcctl on the Pi · *on the dev machine*

Build it, and let the provisioner install it as a service. The same run creates the Pi's SSH key for reaching the PC.

```sh
make build BIN=pcctl
cp target/aarch64-unknown-linux-gnu/release/pcctl provision/bin/
# in provision/pizero.conf:  INSTALL_PCCTL="yes"
make bootstrap                     # re-runs install.sh on the Pi; idempotent
```

The run prints the Pi's public key. It is also on the Pi at `~/.ssh/id_pcctl.pub`. Fetch it for the next step:

```sh
scp -i .keys/id_ed25519_pizero zero@<pi>.local:.ssh/id_pcctl.pub provision/pc/windows/
```

**Check:** `provision/pc/windows/id_pcctl.pub` exists. The service won't start yet because it has no config. That
comes in step 5.

## Step 4 — Arm the PC · *on the PC, elevated PowerShell*

```powershell
cd provision\pc\windows
.\Setup-RemotePower.ps1 -Report                       # look first; changes nothing
.\Setup-RemotePower.ps1 -PublicKey .\id_pcctl.pub     # apply; re-running is the update path
```

It arms the NIC for magic packets and turns off pattern-wake and Green Ethernet. It disables the part of Fast
Startup that disarms the NIC. It installs OpenSSH Server with a `pcpower` account whose key is pinned to a
**forced command**. Whatever the Pi sends, `sshd` runs one dispatcher that accepts only `sleep`, `hibernate`,
`shutdown` or `status`. The details are in [`provision/pc/windows/README.md`](../provision/pc/windows/README.md).

At the end it prints a block of `.env` lines (`PC_MAC`, `PC_HOST`, `WOL_BROADCASTS`, the SSH commands). Keep that
window open.

**Check:**

```powershell
powercfg /a                        # "Standby (S3)" should be available
powercfg /devicequery wake_armed   # your NIC should be listed
```

## Step 5 — Configure pcctl · *on the dev machine*

```sh
make new-env BIN=pcctl             # creates apps/pcctl/.env (gitignored) from the template
```

Edit `apps/pcctl/.env`:

1. Paste the lines `Setup-RemotePower.ps1` printed, replacing the template's.
2. Leave `LISTEN_ADDR=127.0.0.1:8080` and `API_TOKEN=` empty. That is the local listener, for the Pi's own
   programs.
3. Leave `TAILNET_LISTEN_ADDR=127.0.0.1:8081`. Set `ALLOWED_USERS` to your Tailscale login, e.g.
   `you@gmail.com`. It's shown under your name in the Tailscale app, or in `tailscale status`.

Every key is explained in [`apps/pcctl/README.md`](../apps/pcctl/README.md#env-reference). Then ship it and start
the service:

```sh
make env BIN=pcctl                 # copies it to the Pi as ~/pcctl.env
ssh zero@<pi>.local "sudo systemctl restart pcctl && systemctl status pcctl --no-pager"
```

**Check:** the status says `active (running)`, and `make logs BIN=pcctl` shows both listeners:
`local: http://127.0.0.1:8080` and `tailnet: http://127.0.0.1:8081 — Tailscale identity`.

## Step 6 — Prove it on the LAN · *on the Pi, over SSH*

**Stop here until this works.** Everything after this step assumes it does.

```sh
ssh -i ~/.ssh/id_pcctl pcpower@<pc-ip> status    # prints the PC's uptime
ssh -i ~/.ssh/id_pcctl pcpower@<pc-ip> whoami    # must be REFUSED — the forced command at work
./pcctl status                                   # running — <pc-ip>:22 answering
./pcctl sleep                                    # the PC goes to sleep
./pcctl status                                   # down (or asleep/off with a power LED wired)
./pcctl wake --wait                              # running after a few seconds
```

If wake fails, see [Troubleshooting](remote-pc-usage.md#troubleshooting). It's almost always the BIOS (step 1) or
the Wi-Fi caveat below.

## Step 7 — Tailscale everywhere · *on each machine, plus the admin console*

Install Tailscale on the **Pi**, the **PC**, the **phone** and the **laptop**, all signed in to the same
account:

```sh
curl -fsSL https://tailscale.com/install.sh | sh && sudo tailscale up     # on the Pi
```

On Windows, Android and macOS, use the normal app from tailscale.com or the store.

In the [admin console](https://login.tailscale.com/admin/dns), turn on **MagicDNS** and **HTTPS Certificates**.
Note that machine names end up in public Certificate Transparency logs, so don't name the Pi anything sensitive.

**Check:** `tailscale status` on the laptop lists all four devices. Moonlight and RDP to the PC should say
`direct`, not `relay`. If you're stuck on relay, forward UDP 41641 to the PC. That's an optimisation, not a
requirement.

## Step 8 — Put pcctl on the tailnet · *on the Pi*

```sh
sudo tailscale serve --bg http://127.0.0.1:8081
tailscale serve status             # shows https://<pi>.<tailnet>.ts.net → 127.0.0.1:8081
```

`--bg` makes it persistent across reboots. Serve terminates HTTPS and adds a `Tailscale-User-Login` header to every
request from a tailnet user, stripping any copy a client tried to send. pcctl's tailnet listener admits only
logins on `ALLOWED_USERS`. It refuses requests with no login, such as tagged devices, with 401, and other people's
logins with 403.

**Check:** on the laptop, open `https://<pi>.<tailnet>.ts.net`. It shows the PC's state, with no login prompt.

## Step 9 — The phone button · *on the phone (Samsung / Android, Chrome)*

1. Tailscale app: signed in with the login on `ALLOWED_USERS`, and connected.
2. In Chrome, open `https://<pi>.<tailnet>.ts.net` and wait for the state to show.
3. **⋮ menu → Add to home screen → Install.** You get a "PC power" icon that opens full-screen like an app.

That's the everyday remote. It shows the state (running, down, …) and offers Wake, Sleep and Shut down.

**Optional, a quick-settings tile:** install [HTTP Shortcuts](https://http-shortcuts.rmy.ch/), a third-party
open-source app. Create a shortcut with method `POST` and URL `https://<pi>.<tailnet>.ts.net/wake`, with no
authentication needed. Then add it as a Quick Settings tile. The Tailscale login is attached by the tunnel, not
the app.

iPhone instead: open the URL in Safari, **Share → Add to Home Screen**.

**Check:** with the PC asleep and the phone on mobile data, tap the icon, then Wake. It goes to `running`.

## Step 10 — Screen · *PC, laptop, phone*

Install Sunshine on the PC and Moonlight on the laptop and phone. **Pair on the LAN first**, then confirm over the
tailnet. Settings and the RDP alternative are in [`remote-pc-usage.md`](remote-pc-usage.md#part-1--pick-your-screen-tool).

Then close the loop so the PC sleeps by itself when you walk away (on the PC):

```powershell
powercfg /change standby-timeout-ac 30
```

---

## Optional — Power LED and front-panel switch · *soldering iron, then dev machine*

Wire the motherboard's **power-LED header** back to a Pi GPIO through an optocoupler (`POWER_LED_GPIO_PIN`).
`status` can then tell asleep from off from hung, instead of only "running" or "down". Watch your board's LED once
while the PC sleeps:

- It goes **dark**: set `POWER_LED_SLEEP=dark` (the default, and what Intel's spec prescribes). Asleep and off
  both show as `down`. A lit LED on a silent PC shows as `unresponsive`.
- It **blinks**: set `POWER_LED_SLEEP=blink`. Now `asleep` and `off` are told apart.

For boards whose WoL can't work at all, or a hung OS, wire the **PWR_SW / RESET_SW** headers through optocouplers
too (`POWER_SW_GPIO_PIN`, `RESET_SW_GPIO_PIN`). `pcctl press` then works like the case button. Wiring, the **BCM
9–27 pin rule** and the other safety rules are in
[`crates/devices/README.md`](../crates/devices/README.md#the-front-panel-switch--read-this-before-wiring-it).

## Optional — Clap to wake · *Pi*

`clapper` asks pcctl on the same Pi to wake the PC, so it needs no MAC or network settings of its own. See
[`apps/clapper/README.md`](../apps/clapper/README.md).

---

## Background: why it's built this way

### Wake-on-LAN, briefly

A **magic packet** is 102 bytes: six `0xFF` bytes, then the target's MAC repeated 16 times. There is no header, no
checksum and no reply.

1. **It's layer 2.** The NIC has no IP while the machine is off, so the frame has to physically arrive on its
   wire. That's why the Pi has to live on the PC's LAN segment, and why a VPN alone can't do this job.
2. **The UDP wrapper is a costume.** Ports 9 and 7 are conventions; the payload is what matches. `crates/net`
   sends both.
3. **It's unauthenticated.** Anyone who can put a frame on your LAN can boot your PC. Don't rely on SecureOn. The
   real answer is to keep untrusted parties off your LAN.

Broadcasts don't route, which is why the Pi exists instead of a port-forward. Forwarding UDP 9 to the PC looks
like it works. Then it silently stops once the router's ARP entry for the sleeping PC expires, after 5–10 minutes.

### Power states: what can actually be woken

| State | Name | NIC powered? | Resume | WoL? |
|-------|------|---------------|--------|------|
| S0 | Running | yes | — | n/a |
| S0ix | Modern Standby | sometimes | instant | unreliable |
| **S3** | **Sleep** | yes, on standby | ~2 s | **yes — the sweet spot** |
| S4 | Hibernate | usually | ~15 s | yes, if explicitly hibernated |
| S4 | Hybrid shutdown (Fast Startup) | **disarmed** | ~10 s | **no** |
| S5 | Full shutdown | firmware-dependent | ~40 s | only if BIOS keeps NIC armed |

**Fast Startup is the usual culprit.** Microsoft: *"WOL from S4 or S5 is unsupported [after a hybrid shutdown]...
Network adapters are explicitly not armed for WOL in these cases."*
([Microsoft Learn](https://learn.microsoft.com/en-us/troubleshoot/windows-client/setup-upgrade-and-drivers/wake-on-lan-feature)).
The setup script disables `HiberbootEnabled` for that reason.

**Modern Standby (S0ix)** replaces S3 on many recent machines, and WoL from it is hit or miss. Check with `powercfg
/a`. "Standby (S3) available" is good. A desktop with a proper ATX board almost always has real S3.

**Sleep, don't shut down.** Waking takes ~2 s instead of ~40, your session survives, and Windows reliably keeps
the NIC armed. A sleeping PC draws about 2–5 W, against 50–90 W idling at the desktop.

### Sleep vs. hibernate: a trap

The command everyone copies, `rundll32.exe powrprof.dll,SetSuspendState 0,1,0`, ignores its arguments. It
**hibernates whenever hibernation is enabled**. The PC-side dispatcher calls `SetSuspendState` through P/Invoke
instead. `Setup-RemotePower.ps1 -DisableHibernation` removes the ambiguity entirely, at the cost of losing S4.

### If the PC runs Linux instead

```sh
sudo ethtool -s enp5s0 wol g          # arm it (not persistent!)
sudo ethtool enp5s0 | grep Wake-on    # "Wake-on: g" = armed
```

Make it persistent with a `oneshot` systemd unit on `network-online.target`. Point `SLEEP_COMMAND` at `ssh …
systemctl suspend` and `SHUTDOWN_COMMAND` at `systemctl poweroff`.

### The Wi-Fi Pi caveat

If the Pi reaches the LAN over Wi-Fi, three things can drop the packet. pcctl's config routes around all three:

| Problem | Mitigation |
|---|---|
| Wi-Fi broadcast frames are unacknowledged; a lone packet is lost | `WOL_REPEAT=3` — send several bursts |
| Some access points drop `255.255.255.255` but pass the subnet-directed broadcast | `WOL_BROADCASTS` is a list; put the subnet-directed address first |
| The Pi is multi-homed (`wlan0` + the fallback hotspot's `uap0`) | `WOL_BIND` pins the source interface |

### Security review

What an attacker gets at each step, assuming they already have what the step before needs:

| If they have… | They can… | Because |
|---|---|---|
| A packet on your LAN | Boot your PC | WoL is unauthenticated by design |
| The pcctl URL, but no tailnet access | Nothing | the `ts.net` name resolves only inside the tailnet; nothing listens publicly |
| A device on your tailnet, not on `ALLOWED_USERS` | Nothing | 401 (no login, e.g. a tagged device) / 403 (someone else's login) |
| A malicious web page open on your phone | Nothing | pcctl refuses API requests the browser marks cross-site |
| Your phone, unlocked | Wake/sleep/shut down your PC | that's the whole API: no shell, no files |
| A shell on the Pi | Wake/sleep/shut down your PC | the SSH key is pinned to a forced command |
| Your Tailscale account | Everything on the tailnet | **the real crown jewel**, so put MFA on it |

Rules that keep this true, and which pcctl enforces at startup: the tailnet listener must be **loopback**,
otherwise anyone reaching it directly could forge the identity header. It must also have a non-empty
`ALLOWED_USERS`. The local listener off loopback needs an `API_TOKEN`. Never port-forward UDP 9, 3389 or 22.
Keep `.env` files out of git.

---

## Sources

Wake-on-LAN and Windows power states:
- [Microsoft Learn — Wake on LAN behavior](https://learn.microsoft.com/en-us/troubleshoot/windows-client/setup-upgrade-and-drivers/wake-on-lan-feature)
- [Microsoft Learn — SetSuspendState function](https://learn.microsoft.com/en-us/windows/desktop/api/PowrProf/nf-powrprof-setsuspendstate)
- [Dell — Wake-on-LAN troubleshooting and best practices](https://www.dell.com/support/kbdoc/en-us/000129137/wake-on-lan-wol-troubleshooting-best-practices)
- [ArchWiki — Wake-on-LAN](https://wiki.archlinux.org/title/Wake-on-LAN)

Packet delivery, ARP and directed broadcast:
- [Cisco Community — WoL, ARP cache, unicast, directed broadcast](https://community.cisco.com/t5/switching/wake-on-lan-not-working-arp-cache-unicast-direct-broadcast/td-p/3407936)

Remote access and identity:
- [Tailscale — Serve](https://tailscale.com/kb/1312/serve) (identity headers, localhost-only backends)
- [Tailscale — Enabling HTTPS](https://tailscale.com/kb/1153/enabling-https)
- More primary-source notes: [`docs/research/2026-09-25-pcctl-options.md`](research/2026-09-25-pcctl-options.md)

Remote shutdown:
- [Microsoft Learn — OpenSSH Server configuration for Windows](https://learn.microsoft.com/en-us/windows-server/administration/openssh/openssh-server-configuration)
- [Win32-OpenSSH — public key authentication setup](https://github.com/PowerShell/Win32-OpenSSH/wiki/Setup-public-key-based-authentication-for-windows)

Hardware fallback:
- Intel *Front Panel I/O Connectivity Design Guide* (doc 600569): power-LED pull-ups and blink states, and
  power-switch timing (see the research notes for the copy used)
- [rppal — `OutputPin` and reset-on-drop](https://docs.rs/rppal/latest/rppal/gpio/struct.OutputPin.html)
