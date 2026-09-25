mod config;
mod feedback;

use devices::sound::Sound;
use net::http;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How long to wait for pcctl to accept the wake. It answers as soon as the
/// magic packets are out, so this only bounds a wedged or absent pcctl.
const PCCTL_TIMEOUT: Duration = Duration::from_secs(3);

/// Clap-activated wake for the Pi Zero 2.
///
/// A KY-038 sound sensor's D0 pin fires on each loud clap; clap `CLAP_COUNT`
/// times within `CLAP_WINDOW_MS` and clapper asks pcctl, on the same Pi, to
/// wake the PC. pcctl owns the MAC, the broadcast spray and the one-power-
/// operation-at-a-time rule, so clapper doesn't duplicate any of it.
///
/// Usage:
///   clapper        run the clap detector (default)
///   clapper run    run the clap detector
///   clapper wake   ask pcctl to wake the PC once (test)
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Err(e) = config::load(args.iter().cloned()) {
        eprintln!("[clapper] config error: {e}");
        std::process::exit(1);
    }

    let args = appconfig::without_config_flag(&args);
    let cmd = args.get(1).cloned().unwrap_or_else(|| "run".into());
    match cmd.as_str() {
        "run" => run(),
        "wake" => wake_once(),
        other => {
            eprintln!("unknown command: {other:?} (try: run | wake)");
            std::process::exit(2);
        }
    }
}

fn run() {
    println!("=== Clapper ===");
    println!(
        "Clap {}x within {} ms → pcctl wake",
        config::get().clap_count,
        config::get().clap_window_ms
    );

    let cfg = config::get();
    let mut fb = feedback::Feedback::init(cfg.led_gpio_pin, cfg.enable_oled);
    let mut sound = Sound::new(cfg.sound_gpio_pin, cfg.clap_debounce_ms);
    let window = Duration::from_millis(cfg.clap_window_ms);

    // Timestamps of the claps still inside the rolling window.
    let mut claps: VecDeque<Instant> = VecDeque::new();
    fb.idle(cfg.clap_count);

    loop {
        let now = Instant::now();

        // Drop claps that have aged out of the window; reset feedback if the
        // partial sequence just expired.
        let had_claps = !claps.is_empty();
        while let Some(&oldest) = claps.front() {
            if now.duration_since(oldest) > window {
                claps.pop_front();
            } else {
                break;
            }
        }
        if had_claps && claps.is_empty() {
            fb.idle(cfg.clap_count);
        }

        if sound.clapped() {
            claps.push_back(now);
            let n = claps.len() as u32;
            println!("[clap] {n}/{}", cfg.clap_count);
            fb.clap(n, cfg.clap_count);

            if n >= cfg.clap_count {
                trigger(&mut fb);
                claps.clear();
                fb.idle(cfg.clap_count);
            }
        }

        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Why a wake request didn't go through, in the words the OLED shows.
enum WakeError {
    /// Nothing answered on `PCCTL_ADDR` — pcctl isn't running.
    Unreachable(std::io::Error),
    /// pcctl answered but refused or failed (auth, another power operation
    /// already running, the send failed).
    Refused(http::Response),
}

impl WakeError {
    fn oled(&self) -> &'static str {
        match self {
            WakeError::Unreachable(_) => "pcctl nedostupny",
            WakeError::Refused(_) => "Buzeni selhalo",
        }
    }
}

impl std::fmt::Display for WakeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WakeError::Unreachable(e) => write!(f, "pcctl unreachable: {e}"),
            WakeError::Refused(r) => write!(f, "pcctl answered {}: {}", r.status, r.body),
        }
    }
}

/// Asks pcctl to wake the PC — no waiting for it to come up.
fn request_wake() -> Result<http::Response, WakeError> {
    let cfg = config::get();
    match http::post(
        &cfg.pcctl_addr,
        "/wake",
        cfg.pcctl_token.as_deref(),
        PCCTL_TIMEOUT,
    ) {
        Ok(r) if r.is_success() => Ok(r),
        Ok(r) => Err(WakeError::Refused(r)),
        Err(e) => Err(WakeError::Unreachable(e)),
    }
}

/// The clap pattern matched — wake the PC.
fn trigger(fb: &mut feedback::Feedback) {
    println!("[trigger] pcctl wake → {}", config::get().pcctl_addr);
    let msg = match request_wake() {
        Ok(_) => "Zapinam pocitac",
        Err(e) => {
            eprintln!("[wake] {e}");
            e.oled()
        }
    };
    fb.triggered(msg);
}

fn wake_once() {
    println!("[wake] pcctl → {}", config::get().pcctl_addr);
    match request_wake() {
        Ok(r) => println!("[wake] ok: {}", r.body),
        Err(e) => {
            eprintln!("[wake] {e}");
            std::process::exit(1);
        }
    }
}
