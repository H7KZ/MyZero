# clapper

Clap-activated wake for the Pi Zero 2. Clap a few times and the Pi boots your PC — no cloud, no accounts, no
microphone, no tokens.

> **clap · clap** → clapper asks [`pcctl`](../pcctl/README.md) on the same Pi to wake the PC → PC turns on.

clapper doesn't send magic packets itself. pcctl already owns the PC's MAC, the broadcast spray that survives Wi-Fi,
and the rule that only one power operation runs at a time. So a clap is just one more local caller of
`POST /wake` on pcctl's loopback listener. **pcctl must be installed and running.**

## How it works

A **KY-038 sound sensor** (LM393 comparator) drives its **D0** pin HIGH whenever a sound crosses a knob-set threshold.
clapper counts those pulses: `CLAP_COUNT`
claps within `CLAP_WINDOW_MS` fire the action.

```
 sound sensor D0 ──edge──►  clap counter (window + debounce)   src/main.rs
                                 │  N claps within the window
                                 ▼
                          POST /wake → pcctl on 127.0.0.1        [net::http]
                          + LED / OLED status (optional)         src/feedback.rs → devices
```

> The sensor is **not** a microphone — D0 is only a "loud enough" flag and A0
> (analog) is unusable on the Pi (no ADC). So this is a clap switch, not speech.
> Real voice commands would need a proper USB or I2S mic (deliberately out of
> scope — YAGNI).

## Modules

| File / crate      | Responsibility                                           |
|-------------------|----------------------------------------------------------|
| `devices::sound`  | Read the sensor's D0 pin, debounced per clap             |
| `src/main.rs`     | Clap-counting loop → trigger                             |
| `net` (crate)     | `http::post` — minimal loopback HTTP client (unit-tested) |
| `src/feedback.rs` | Optional LED + OLED status (`devices` crate)             |
| `src/config.rs`   | Runtime config loaded from `.env` via [`appconfig`](../../crates/config/README.md) |

## Hardware

Sensor: `+ → 5V`, `G → GND`, `D0 → SOUND_GPIO_PIN` (BCM). Leave `A0`
unconnected. Optional status **LED** (`LED_GPIO_PIN`) and the shared **SH1106 OLED** (`ENABLE_OLED=true`) — wiring in
[`devices`](../../crates/devices/README.md).

## Build & run

Pure GPIO + std, so it cross-compiles cleanly (no native libs):

```sh
cp .env.example .env      # set SOUND_GPIO_PIN; PCCTL_ADDR must match pcctl's LISTEN_ADDR
make ship BIN=clapper && make run BIN=clapper   # from repo root

./clapper        # run the clap detector (default)
./clapper wake   # ask pcctl to wake the PC once (test the whole path)
```

The PC side is pcctl's: once `pcctl wake --wait` works (see
[`docs/remote-pc-setup.md`](../../docs/remote-pc-setup.md), step 6), a clap works too. If pcctl isn't running the
OLED says *pcctl nedostupny*; if pcctl refuses (e.g. another power operation in flight) it says *Buzeni selhalo*.

Tuning: raise `CLAP_DEBOUNCE_MS` if one clap counts twice; lower the sensor's potentiometer sensitivity if ambient noise
triggers it.

## Autostart (systemd)

Unit at
[`provision/systemd/clapper.service`](../../provision/systemd/clapper.service) (ordered after `pcctl.service`), or set
`INSTALL_CLAPPER="yes"` — together with `INSTALL_PCCTL="yes"` — in `pizero.conf` and run the provisioner.

## `.env` reference

Read at startup, not baked in — see [`crates/config`](../../crates/config/README.md) for the file-lookup order
and precedence. No rebuild needed after an edit, just a restart.

| Key                                                  | Meaning                                              |
|------------------------------------------------------|------------------------------------------------------|
| `SOUND_GPIO_PIN`                                     | BCM pin wired to the sensor's D0.                    |
| `CLAP_COUNT`                                         | Claps needed within the window to fire.              |
| `CLAP_WINDOW_MS`                                     | Window all claps must fall within.                   |
| `CLAP_DEBOUNCE_MS`                                   | Per-clap debounce (collapses one clap's edge burst). |
| `LED_GPIO_PIN`                                       | Status LED (BCM); `0` = none.                        |
| `ENABLE_OLED`                                        | `true`/`false` — drive the SH1106.                   |
| `PCCTL_ADDR`                                         | pcctl's local listener (its `LISTEN_ADDR`).          |
| `PCCTL_TOKEN`                                        | Only if that listener requires an `API_TOKEN`.       |

`.env` is **gitignored**; `.env.example` is the template.
