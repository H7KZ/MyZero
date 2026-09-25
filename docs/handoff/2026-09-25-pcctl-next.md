# Handoff — pcctl: what's next

Written 2026-09-25, after the brainstorm in [2026-09-25-pcctl-brainstorm.md](2026-09-25-pcctl-brainstorm.md).
Decisions from that session: [ADR 0001](../adr/0001-tailscale-identity-auth.md) (Tailscale identity, two
listeners) and [ADR 0002](../adr/0002-pcctl-scope-power-only.md) (Power only: no Home Assistant, no scheduler, no
PC agent). Vocabulary is in [CONTEXT.md](../../CONTEXT.md). Research is in
[docs/research/2026-09-25-pcctl-options.md](../research/2026-09-25-pcctl-options.md).

## Shipped in that session

- A tailnet listener behind `tailscale serve`, with an `ALLOWED_USERS` allowlist. `?token=` is gone.
- Five power states (running / asleep / off / unresponsive / down). The LED is sampled over a window, and
  `POWER_LED_SLEEP` says what the board's LED does in sleep.
- An installable phone page (manifest and icons), which gets its data from `/status`.
- clapper wakes through pcctl (`POST /wake` on loopback) and no longer has its own WoL config.
- `--config <path>` no longer breaks subcommand parsing in pcctl or clapper.
- The docs: a per-machine table and a step-by-step setup. The "Moonlight HTTP wake" claim was false and is removed.

## To verify on real hardware (unverified so far)

1. `tailscale serve` on the Pi actually forwards `Tailscale-User-Login` for the phone's user. Check with
   `make logs BIN=pcctl`: the log line shows the login. Also check whether it does so when the Pi itself is tagged
   (research, open item 2).
2. Chrome on the S24 offers **Install** (not just a shortcut) for the `ts.net` page.
3. The board's LED behaviour in sleep. Set `POWER_LED_SLEEP` accordingly.
4. The tailscaled version on the Pi. It needs ≥ 1.92 only if app capabilities are ever used.

## Deferred work, roughly by value

1. **Auto-transfer of the PC's `.env` block.** `Setup-RemotePower.ps1` prints lines to paste. It could write them
   straight into `apps/pcctl/.env` when run from the repo, merging rather than overwriting. That's the biggest
   remaining setup papercut.
2. **Tailscale in the provisioner.** An optional `INSTALL_TAILSCALE` step in `install.sh`: install, `tailscale up`
   with an auth key, and `tailscale serve --bg http://127.0.0.1:8081`. Right now it's manual step 8.
3. **`pcctl doctor`.** Check each link in order and name the first broken one: config, probe reachability, SSH
   forced command (`status`), the WoL broadcast interface, whether `tailscale serve status` points at the tailnet
   listener, and whether `ALLOWED_USERS` is non-empty.
4. **Fake-PC end-to-end test.** A probe listener plus a fake `ssh` on `PATH`, driving `pcctl serve` through both
   listeners. The seam is `control` behind `http`.
5. **Config validation from the Intel spec:** `PRESS_MS ≥ 50`, `PRESS_COOLDOWN_SECS ≥ 2`.
6. **One-command two-machine provisioning.** An orchestrator run from the PC that does the Pi bootstrap, then
   `Setup-RemotePower`, then the `.env` transfer. It depends on 1 and 2.
7. **Wake reliability numbers.** Log the time to running for each wake, and show the recent median on the page.
