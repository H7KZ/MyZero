# pcctl owns the Power layer only; the PC side stays an SSH forced command

pcctl turns the PC on and off and reports its power state. Nothing else is its job:

- **No Home Assistant / MQTT integration**, now or later. HA isn't run here. Its built-in `wake_on_lan` already
  covers wake + ping for anyone who does, and an MQTT client would pull Tokio into a size-tuned Zero 2 binary.
- **No scheduler.** A systemd timer running `pcctl wake` / `pcctl sleep` already does scheduled power.
- **No Reach or Screen.** Tailscale and Moonlight/RDP handle those.
- **No agent on the PC.** Sleep and shutdown stay an OpenSSH forced command into a restricted `pcpower` account
  (`pcpower.ps1`). That means zero new software on Windows, and a compromised Pi can only power the PC down. A Rust
  service with its own auth and update path would add risk without adding a capability.

Revisit only if a Power-layer need appears that SSH can't express. One example would be reading state that
Windows alone knows.
