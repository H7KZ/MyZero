//! Runtime config: env vars, optionally filled in by a `.env` file (see
//! [`appconfig::Env`] for the lookup order). Loaded once at startup by
//! [`load`]; every other module reads it back through [`get`].

use appconfig::{ConfigError, Env};
use std::sync::OnceLock;

static CONFIG: OnceLock<Config> = OnceLock::new();

pub struct Config {
    /// Where config actually came from — an `.env` path, or "environment"
    /// when no file was found.
    pub source: String,

    // ── Target PC ────────────────────────────────────────────────────────
    /// MAC of the PC's wired NIC, e.g. "AA-BB-CC-DD-EE-FF" (also accepts ':').
    pub pc_mac: String,
    /// Hostname or IP for the liveness probe.
    pub pc_host: String,
    /// TCP port that proves the PC is usable (22 / 3389 / 47989).
    pub pc_probe_port: u16,

    // ── Wake-on-LAN ──────────────────────────────────────────────────────
    /// Broadcast addresses to spray the magic packet at, in order.
    pub wol_broadcasts: Vec<String>,
    /// UDP ports to send to; falls back to the conventional 9 + 7.
    pub wol_ports: Vec<u16>,
    /// Local IP to send from, pinning the outgoing interface. `None` = kernel picks.
    pub wol_bind: Option<String>,
    /// Bursts of magic packets to send per wake.
    pub wol_repeat: u32,

    // ── Power-down commands ──────────────────────────────────────────────
    /// Shell command line for `pcctl sleep`. Empty = verb disabled.
    pub sleep_command: String,
    /// Shell command line for `pcctl shutdown`. Empty = verb disabled.
    pub shutdown_command: String,
    /// Seconds before a power-down command is killed.
    pub command_timeout_secs: u64,

    // ── Hardware fallback: the front-panel switch ───────────────────────
    /// BCM pin wired to PWR_SW through an optocoupler. `None` = not wired.
    pub power_sw_gpio_pin: Option<u8>,
    /// BCM pin wired to RESET_SW. `None` = not wired.
    pub reset_sw_gpio_pin: Option<u8>,
    /// BCM pin reading the front-panel power LED. `None` = not wired.
    pub power_led_gpio_pin: Option<u8>,
    /// True if the LED wiring pulls the line low while lit.
    #[cfg_attr(not(feature = "gpio"), allow(dead_code))]
    pub power_led_invert: bool,
    /// How long one LED reading watches the pin, to catch a blink.
    #[cfg_attr(not(feature = "gpio"), allow(dead_code))]
    pub power_led_sample_ms: u64,
    /// True if this board blinks the power LED in sleep; false if it goes
    /// dark (the Intel front-panel spec's single-colour behaviour).
    pub power_led_blinks_in_sleep: bool,
    /// Short press — the ACPI power event (on, or graceful shutdown).
    pub press_ms: u64,
    /// Long press — the hard cut. Requires explicit confirmation.
    pub force_off_ms: u64,
    /// Reset pulse length.
    pub reset_ms: u64,
    /// Minimum gap between actuations.
    pub press_cooldown_secs: u64,

    // ── HTTP control API ─────────────────────────────────────────────────
    /// `ip:port` for local callers (and, with a token, LAN clients).
    pub listen_addr: String,
    /// Bearer token for `listen_addr`; empty = no auth (loopback only).
    pub api_token: String,
    /// Loopback `ip:port` that `tailscale serve` proxies to. `None` = off.
    pub tailnet_listen_addr: Option<String>,
    /// Tailscale logins allowed through `tailnet_listen_addr`, lowercased.
    pub allowed_users: Vec<String>,
    /// Seconds `--wait` polls for the PC to answer on `pc_probe_port`.
    pub wake_timeout_secs: u64,
}

/// Loads config from the process environment plus an optional `.env` file
/// (`--config <path>` / `ENV_FILE`, else `.env` next to the binary or in the
/// CWD). Errors out with a clear message if a required key is missing or
/// unparseable.
pub fn load(args: impl IntoIterator<Item = String>) -> Result<(), ConfigError> {
    let args: Vec<String> = args.into_iter().collect();
    let env = Env::load(args.iter().cloned());

    let wol_ports: Vec<u16> = split_list(&env.get_or("WOL_PORTS", ""))
        .iter()
        .filter_map(|p| p.parse().ok())
        .collect();
    let wol_ports = if wol_ports.is_empty() {
        net::wol::DEFAULT_PORTS.to_vec()
    } else {
        wol_ports
    };

    let wol_bind = env.get_or("WOL_BIND", "");
    let wol_bind = (!wol_bind.trim().is_empty()).then(|| wol_bind.trim().to_string());

    let tailnet_listen_addr = env.get_or("TAILNET_LISTEN_ADDR", "");
    let tailnet_listen_addr =
        (!tailnet_listen_addr.trim().is_empty()).then(|| tailnet_listen_addr.trim().to_string());

    let power_led_blinks_in_sleep = match env.get_or("POWER_LED_SLEEP", "dark").trim() {
        "dark" => false,
        "blink" => true,
        other => {
            return Err(ConfigError(format!(
                "POWER_LED_SLEEP={other:?} — expected dark or blink"
            )))
        }
    };

    let config = Config {
        source: env
            .source
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "environment (no .env file found)".to_string()),

        pc_mac: env.require("PC_MAC")?,
        pc_host: env.require("PC_HOST")?,
        pc_probe_port: env.require_parse("PC_PROBE_PORT")?,

        wol_broadcasts: split_list(&env.get_or("WOL_BROADCASTS", "")),
        wol_ports,
        wol_bind,
        wol_repeat: env.require_parse("WOL_REPEAT")?,

        sleep_command: env.get_or("SLEEP_COMMAND", ""),
        shutdown_command: env.get_or("SHUTDOWN_COMMAND", ""),
        command_timeout_secs: env.require_parse("COMMAND_TIMEOUT_SECS")?,

        power_sw_gpio_pin: env.optional_pin("POWER_SW_GPIO_PIN")?,
        reset_sw_gpio_pin: env.optional_pin("RESET_SW_GPIO_PIN")?,
        power_led_gpio_pin: env.optional_pin("POWER_LED_GPIO_PIN")?,
        power_led_invert: env.bool_flag("POWER_LED_INVERT"),
        power_led_sample_ms: env.parse_or("POWER_LED_SAMPLE_MS", 2000)?,
        power_led_blinks_in_sleep,
        press_ms: env.require_parse("PRESS_MS")?,
        force_off_ms: env.require_parse("FORCE_OFF_MS")?,
        reset_ms: env.require_parse("RESET_MS")?,
        press_cooldown_secs: env.require_parse("PRESS_COOLDOWN_SECS")?,

        listen_addr: env.require("LISTEN_ADDR")?,
        api_token: env.get_or("API_TOKEN", ""),
        tailnet_listen_addr,
        allowed_users: split_list(&env.get_or("ALLOWED_USERS", ""))
            .into_iter()
            .map(|u| u.to_lowercase())
            .collect(),
        wake_timeout_secs: env.require_parse("WAKE_TIMEOUT_SECS")?,
    };

    // Checked here (not just in http::serve) so `pcctl config` and every other
    // verb see the same validation up front.
    check_listeners(
        &config.listen_addr,
        &config.api_token,
        config.tailnet_listen_addr.as_deref(),
        &config.allowed_users,
    )
    .map_err(ConfigError)?;

    let _ = CONFIG.set(config);
    Ok(())
}

/// The loaded config. Panics if called before [`load`] — every entry point
/// calls it first thing in `main`.
pub fn get() -> &'static Config {
    CONFIG.get().expect("config::load was not called")
}

/// Splits a comma-separated config value, dropping blanks.
fn split_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// pcctl's hard security rules for what it will listen on.
///
/// - `LISTEN_ADDR` off loopback needs a token: an open power switch reachable
///   from the network is a power switch for anyone who can route to it.
/// - `TAILNET_LISTEN_ADDR` must be loopback: it trusts the identity headers
///   `tailscale serve` adds, and anyone who can reach it directly could forge
///   them.
/// - `TAILNET_LISTEN_ADDR` needs `ALLOWED_USERS`: fail closed rather than let
///   every tailnet user (or a device shared into the tailnet) in.
fn check_listeners(
    listen_addr: &str,
    api_token: &str,
    tailnet_listen_addr: Option<&str>,
    allowed_users: &[String],
) -> Result<(), String> {
    if api_token.trim().is_empty() && !is_loopback(listen_addr) {
        return Err(format!(
            "refusing to configure LISTEN_ADDR={listen_addr} without an API_TOKEN — set one in .env (openssl rand -hex 32)"
        ));
    }
    if let Some(tailnet) = tailnet_listen_addr {
        if !is_loopback(tailnet) {
            return Err(format!(
                "TAILNET_LISTEN_ADDR={tailnet} must be a loopback address (127.0.0.1:PORT) — it trusts tailscale serve's identity headers, which anyone reaching it directly could forge"
            ));
        }
        if tailnet == listen_addr {
            return Err(format!(
                "TAILNET_LISTEN_ADDR and LISTEN_ADDR are both {tailnet} — they must be different ports"
            ));
        }
        if allowed_users.is_empty() {
            return Err(
                "TAILNET_LISTEN_ADDR is set but ALLOWED_USERS is empty — list the Tailscale logins allowed in (e.g. you@example.com)"
                    .into(),
            );
        }
    }
    Ok(())
}

/// Is this bind address reachable only from the Pi itself?
pub fn is_loopback(addr: &str) -> bool {
    let host = addr.rsplit_once(':').map_or(addr, |(h, _)| h);
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host == "localhost" || host == "::1" || host.starts_with("127.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn users(list: &[&str]) -> Vec<String> {
        list.iter().map(|u| u.to_string()).collect()
    }

    #[test]
    fn open_listen_addr_needs_a_token() {
        assert!(check_listeners("127.0.0.1:8080", "", None, &[]).is_ok());
        assert!(check_listeners("0.0.0.0:8080", "", None, &[]).is_err());
        assert!(check_listeners("0.0.0.0:8080", "tok", None, &[]).is_ok());
    }

    #[test]
    fn tailnet_listener_must_be_loopback() {
        let me = users(&["me@example.com"]);
        assert!(check_listeners("127.0.0.1:8080", "", Some("127.0.0.1:8081"), &me).is_ok());
        let err = check_listeners("127.0.0.1:8080", "", Some("100.64.0.1:8081"), &me).unwrap_err();
        assert!(err.contains("loopback"), "{err}");
    }

    #[test]
    fn tailnet_listener_fails_closed_without_an_allowlist() {
        let err = check_listeners("127.0.0.1:8080", "", Some("127.0.0.1:8081"), &[]).unwrap_err();
        assert!(err.contains("ALLOWED_USERS"), "{err}");
    }

    #[test]
    fn the_two_listeners_cannot_share_a_port() {
        let me = users(&["me@example.com"]);
        assert!(check_listeners("127.0.0.1:8080", "", Some("127.0.0.1:8080"), &me).is_err());
    }
}
