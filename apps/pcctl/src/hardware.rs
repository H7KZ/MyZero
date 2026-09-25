//! The front-panel switch fallback, behind the `gpio` feature.
//!
//! Everything else in `pcctl` is pure std and runs anywhere; this is the one
//! part that needs `rppal` and therefore a Linux host. Without the feature the
//! same functions compile to a clear "not built in" message, so the CLI and the
//! HTTP API keep the same shape on every platform.
//!
//! Switches are claimed per actuation rather than held open for the process's
//! lifetime: outside a press the pin is an ordinary input, which is the state
//! the optocoupler reads as "button not pressed".

use crate::config;
use std::time::Duration;

/// What the front-panel power LED did over one sampling window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(not(feature = "gpio"), allow(dead_code))]
pub enum LedReading {
    Dark,
    Lit,
    /// Changed at least once inside the window — a sleep blink, or a PWM
    /// "breathing" LED seen through the optocoupler.
    Blinking,
}

impl LedReading {
    /// Reduces a window of samples to one reading. `None` for an empty window.
    ///
    /// A single sample can't tell a blink from a steady state — it just lands
    /// on whichever half of the blink cycle happens to be current — so the
    /// caller samples across a window longer than the slowest blink.
    #[cfg_attr(not(feature = "gpio"), allow(dead_code))]
    pub fn from_samples(samples: &[bool]) -> Option<Self> {
        let first = *samples.first()?;
        Some(if samples.iter().any(|&s| s != first) {
            LedReading::Blinking
        } else if first {
            LedReading::Lit
        } else {
            LedReading::Dark
        })
    }
}

/// What a press is meant to achieve — which decides the pulse length and
/// whether the caller has to confirm it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Actuation {
    /// A tap on PWR_SW: powers an off machine on, or asks a running one to shut
    /// down gracefully via ACPI. Safe — it's the case button.
    Press,
    /// PWR_SW held past the ATX force-off threshold. Cuts power under the OS's
    /// feet and loses unsaved work.
    ForceOff,
    /// RESET_SW. Same abruptness as ForceOff, minus the power cycle.
    Reset,
}

impl Actuation {
    pub fn name(self) -> &'static str {
        match self {
            Actuation::Press => "press",
            Actuation::ForceOff => "force-off",
            Actuation::Reset => "reset",
        }
    }

    /// Actuations that destroy unsaved work need `confirm=<name>` in the
    /// request. A short press doesn't — it's what the case button does.
    pub fn needs_confirmation(self) -> bool {
        !matches!(self, Actuation::Press)
    }

    #[cfg_attr(not(feature = "gpio"), allow(dead_code))]
    fn hold(self) -> Duration {
        let cfg = config::get();
        Duration::from_millis(match self {
            Actuation::Press => cfg.press_ms,
            Actuation::ForceOff => cfg.force_off_ms,
            Actuation::Reset => cfg.reset_ms,
        })
    }

    #[cfg_attr(not(feature = "gpio"), allow(dead_code))]
    fn pin(self) -> Option<u8> {
        let cfg = config::get();
        match self {
            Actuation::Press | Actuation::ForceOff => cfg.power_sw_gpio_pin,
            Actuation::Reset => cfg.reset_sw_gpio_pin,
        }
    }
}

#[cfg(feature = "gpio")]
mod imp {
    use super::{Actuation, LedReading};
    use crate::config;
    use devices::powerswitch::{PowerLed, PowerSwitch};
    use std::time::{Duration, Instant};

    /// Gap between LED samples — fine enough to catch a PWM "breathing" LED
    /// mid-ramp, coarse enough to be free on the Zero 2.
    const LED_SAMPLE_EVERY: Duration = Duration::from_millis(20);

    pub fn actuate(what: Actuation) -> Result<String, String> {
        let Some(pin) = what.pin() else {
            return Err(format!(
                "{}: no GPIO wired (set {} in .env)",
                what.name(),
                match what {
                    Actuation::Reset => "RESET_SW_GPIO_PIN",
                    _ => "POWER_SW_GPIO_PIN",
                }
            ));
        };

        let mut switch = PowerSwitch::new(pin).map_err(|e| format!("{}: {e}", what.name()))?;

        // The cooldown across actuations is enforced by the caller
        // (control.rs)'s process-wide `LAST_ACTUATION` — a switch built fresh
        // for each actuation has no memory of the last one to enforce it here.
        let held = switch
            .actuate(what.hold())
            .map_err(|e| format!("{}: {e}", what.name()))?;

        Ok(format!(
            "{}: held BCM {pin} for {} ms",
            what.name(),
            held.as_millis()
        ))
    }

    /// Watches the PC's power LED for `POWER_LED_SAMPLE_MS`. `None` if no LED
    /// is wired or the GPIO can't be read.
    pub fn power_led() -> Option<LedReading> {
        let cfg = config::get();
        let pin = cfg.power_led_gpio_pin?;
        let led = PowerLed::new(pin, cfg.power_led_invert).ok()?;

        let window = Duration::from_millis(cfg.power_led_sample_ms);
        let started = Instant::now();
        let mut samples = vec![led.is_lit()];
        while started.elapsed() < window {
            std::thread::sleep(LED_SAMPLE_EVERY);
            samples.push(led.is_lit());
        }
        LedReading::from_samples(&samples)
    }

    /// Drives every configured switch low, releasing anything a previous crash
    /// left asserted. Called once at service start.
    pub fn release_all() {
        let cfg = config::get();
        for pin in [cfg.power_sw_gpio_pin, cfg.reset_sw_gpio_pin]
            .into_iter()
            .flatten()
        {
            // Construction drives the pin low; dropping it hands the pin back.
            match PowerSwitch::new(pin) {
                Ok(_) => println!("[pcctl] released BCM {pin}"),
                Err(e) => eprintln!("[pcctl] could not release BCM {pin}: {e}"),
            }
        }
    }

    pub fn available() -> bool {
        let cfg = config::get();
        cfg.power_sw_gpio_pin.is_some() || cfg.reset_sw_gpio_pin.is_some()
    }
}

#[cfg(not(feature = "gpio"))]
mod imp {
    use super::{Actuation, LedReading};

    pub fn actuate(what: Actuation) -> Result<String, String> {
        Err(format!(
            "{}: this build has no GPIO support (built with --no-default-features)",
            what.name()
        ))
    }

    pub fn power_led() -> Option<LedReading> {
        None
    }

    pub fn release_all() {}

    pub fn available() -> bool {
        false
    }
}

pub use imp::{actuate, available, power_led, release_all};

#[cfg(test)]
mod tests {
    use super::LedReading;

    #[test]
    fn steady_windows_read_as_lit_or_dark() {
        assert_eq!(LedReading::from_samples(&[true; 5]), Some(LedReading::Lit));
        assert_eq!(
            LedReading::from_samples(&[false; 5]),
            Some(LedReading::Dark)
        );
    }

    #[test]
    fn any_change_inside_the_window_is_a_blink() {
        assert_eq!(
            LedReading::from_samples(&[false, false, true, true]),
            Some(LedReading::Blinking)
        );
        assert_eq!(
            LedReading::from_samples(&[true, true, true, false]),
            Some(LedReading::Blinking)
        );
    }

    #[test]
    fn an_empty_window_is_no_reading() {
        assert_eq!(LedReading::from_samples(&[]), None);
    }
}
