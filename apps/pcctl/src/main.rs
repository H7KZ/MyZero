mod config;
mod control;
mod hardware;
mod http;

/// Remote power control for the PC, from the Pi.
///
/// The Pi sits on the PC's LAN segment permanently and draws about a watt, so
/// it can do the one thing a VPN can't: put a layer-2 magic packet on the wire.
/// Everything else (probing, sleeping, shutting down) is layer 3 and rides SSH.
///
/// Usage:
///   pcctl status            running / asleep / off / unresponsive / down
///   pcctl wake [--wait]     send the magic packet; --wait blocks until it answers
///   pcctl sleep             run SLEEP_COMMAND on the PC
///   pcctl shutdown          run SHUTDOWN_COMMAND on the PC
///   pcctl press             tap the front-panel power switch (GPIO)
///   pcctl force-off --yes   hold it past the ATX cut-off — loses unsaved work
///   pcctl reset --yes       pulse the front-panel reset switch
///   pcctl serve             HTTP control API + phone page
///   pcctl config            print the loaded configuration
fn main() {
    let all_args: Vec<String> = std::env::args().collect();
    if let Err(e) = config::load(all_args.iter().cloned()) {
        eprintln!("[pcctl] config error: {e}");
        std::process::exit(1);
    }

    let args: Vec<String> = appconfig::without_config_flag(all_args.get(1..).unwrap_or_default());
    let cmd = args.first().map(String::as_str).unwrap_or("status");
    let flags: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();

    let outcome = match cmd {
        "status" => control::status(),
        "wake" => control::wake(flags.contains(&"--wait")),
        "sleep" => control::sleep(),
        "shutdown" => control::shutdown(),
        // --yes is the CLI spelling of the API's confirm=<verb>: a long press
        // cuts power under the OS's feet, so it is never one typo away.
        "press" => control::actuate(hardware::Actuation::Press, true),
        "force-off" => control::actuate(hardware::Actuation::ForceOff, flags.contains(&"--yes")),
        "reset" => control::actuate(hardware::Actuation::Reset, flags.contains(&"--yes")),
        "serve" => {
            if let Err(e) = http::serve() {
                eprintln!("[pcctl] serve failed: {e}");
                std::process::exit(1);
            }
            return;
        }
        "config" => {
            print_config();
            return;
        }
        "--help" | "-h" | "help" => {
            print_usage();
            return;
        }
        other => {
            eprintln!("unknown command: {other:?}");
            print_usage();
            std::process::exit(2);
        }
    };

    println!(
        "[{}] {}",
        if outcome.ok { "ok" } else { "fail" },
        outcome.message
    );
    if !outcome.ok {
        std::process::exit(1);
    }
}

fn print_usage() {
    eprintln!(
        "\
pcctl — remote power control for the PC

  pcctl status            running / asleep / off / unresponsive / down
  pcctl wake [--wait]     send the Wake-on-LAN magic packet
  pcctl sleep             run SLEEP_COMMAND on the PC
  pcctl shutdown          run SHUTDOWN_COMMAND on the PC
  pcctl press             tap the front-panel power switch (GPIO)
  pcctl force-off --yes   hold it past the ATX cut-off — loses unsaved work
  pcctl reset --yes       pulse the front-panel reset switch
  pcctl serve             HTTP control API + phone page (LISTEN_ADDR,
                          TAILNET_LISTEN_ADDR)
  pcctl config            print the loaded configuration

Configuration is read at startup from the environment, plus an optional \
.env file (--config <path> / ENV_FILE, else .env next to the binary or in \
the CWD)."
    );
}

fn print_config() {
    let cfg = config::get();
    println!("config source:  {}", cfg.source);
    println!("PC_MAC:         {}", cfg.pc_mac);
    println!("probe:          {}:{}", cfg.pc_host, cfg.pc_probe_port);
    println!(
        "wol:            {} ports {:?} ×{} bursts, from {}",
        cfg.wol_broadcasts.join(", "),
        cfg.wol_ports,
        cfg.wol_repeat,
        cfg.wol_bind
            .as_deref()
            .unwrap_or("(kernel picks interface)")
    );
    println!(
        "front panel:    {}",
        match (cfg.power_sw_gpio_pin, cfg.reset_sw_gpio_pin) {
            (None, None) => "(no switch wired)".to_string(),
            (pwr, rst) => format!(
                "PWR_SW {}, RESET_SW {} — press {} ms, force-off {} ms",
                pin(pwr),
                pin(rst),
                cfg.press_ms,
                cfg.force_off_ms
            ),
        }
    );
    println!(
        "power LED:      {}",
        match cfg.power_led_gpio_pin {
            None => "(not wired — asleep and off both read as down)".to_string(),
            Some(p) => format!(
                "BCM {p}, sampled {} ms, {} in sleep",
                cfg.power_led_sample_ms,
                if cfg.power_led_blinks_in_sleep {
                    "blinks"
                } else {
                    "dark"
                }
            ),
        }
    );
    println!(
        "gpio support:   {}",
        if cfg!(feature = "gpio") {
            "compiled in"
        } else {
            "absent (--no-default-features build)"
        }
    );
    println!("sleep:          {}", or_unset(&cfg.sleep_command));
    println!("shutdown:       {}", or_unset(&cfg.shutdown_command));
    println!(
        "local listen:   {} — {}",
        cfg.listen_addr,
        if cfg.api_token.trim().is_empty() {
            "no token (loopback only)"
        } else {
            "API_TOKEN required"
        }
    );
    println!(
        "tailnet listen: {}",
        match &cfg.tailnet_listen_addr {
            None => "(off)".to_string(),
            Some(addr) => format!("{addr} — allowed: {}", cfg.allowed_users.join(", ")),
        }
    );
    println!("wake timeout:   {}s", cfg.wake_timeout_secs);
}

fn pin(value: Option<u8>) -> String {
    value.map_or_else(|| "off".to_string(), |p| format!("BCM {p}"))
}

fn or_unset(value: &str) -> &str {
    if value.trim().is_empty() {
        "(disabled)"
    } else {
        value
    }
}
