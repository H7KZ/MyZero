# MyZero

A Raspberry Pi Zero 2 W that lives on the home LAN and runs small embedded apps; the largest, `pcctl`, controls the
power of a Windows gaming PC from anywhere on the tailnet.

## Layers

**Reach**:
How packets get from a remote device to the flat at all — Tailscale. Not pcctl's job.
_Avoid_: VPN, remote access

**Power**:
Turning the PC on and off and knowing which it is. The only layer pcctl owns.

**Screen**:
Seeing and using the PC's desktop — Sunshine/Moonlight or RDP. Not pcctl's job.
_Avoid_: remote desktop (as a layer name)

## Power states

**Power state**:
What the Pi can observe about the PC at one moment; exactly one of the five below.
_Avoid_: up, status (as a noun for the state)

**Running**:
The PC answers the probe.
_Avoid_: up, on, awake

**Asleep**:
No probe answer, on a board whose power LED blinks in sleep, and it is blinking — suspended to RAM.
_Avoid_: standby, suspended, S3 (in user-facing text)

**Off**:
No probe answer, on a board whose power LED blinks in sleep, and it is dark — shut down or hibernated.
_Avoid_: S5

**Unresponsive**:
No probe answer, yet the power LED says the PC is powered — still booting, or hung.
_Avoid_: stuck, frozen

**Down**:
No probe answer, and the LED can't tell Asleep from Off — none is wired, or the board keeps it dark in sleep.
_Avoid_: unreachable, offline

**Probe**:
A TCP connection attempt to one port on the PC; answering it is the definition of Running.
_Avoid_: ping, knock

## Power operations

**Power operation**:
Any action that changes the PC's power state. At most one runs at a time.

**Wake**:
Sending magic packets to the PC's wired NIC, optionally waiting until it is Running.

**Sleep** / **Shutdown**:
Asking the running OS to suspend or power off, over SSH into a restricted Windows account.

**Actuation**:
Closing a front-panel switch contact through the optocoupler — a **Press**, a **Force-off** (held past the ATX
cut-off) or a **Reset**. Force-off and Reset need explicit confirmation.
_Avoid_: button press (ambiguous with the physical case button)

## Callers

**Tailnet user**:
A person whose request reaches pcctl through `tailscale serve` and carries their Tailscale login.

**Allowed user**:
A tailnet user whose login is on pcctl's allowlist; anyone else is refused.

**Local caller**:
A process on the Pi itself (clapper, a systemd timer, a shell) talking to pcctl over loopback.
_Avoid_: internal client
