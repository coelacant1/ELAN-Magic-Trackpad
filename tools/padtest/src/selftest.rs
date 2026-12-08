//! `padtest selftest` injects synthetic touches and checks what macOS decodes.
//!
//! For each transport the bridge is switched over its console, then fed `inject` commands.
//! That exercises everything after the pad: frame assembly, the personality, the transport and
//! the host driver. Three or more fingers only hold still, so they trigger no system gestures.
//! The input shield holds the cursor, so nothing happens on screen. Its event counts show
//! whether a swipe was recognized as pointing or scrolling.

mod bridge;

use std::process::ExitCode;
use std::time::{Duration, Instant};

use crate::cli::SelftestOptions;
use crate::events::{self, MacFrame};
use crate::macos;
use crate::shield::{self, Shield};
use bridge::{Bridge, Injected};

const MAX_FINGERS: usize = 5;
const HOLD_MS: u32 = 500;
const SWIPE_MS: u32 = 600;
/// Sets the least x travel (of 1.0) a swipe must show.
const MIN_SWIPE_TRAVEL: f32 = 0.2;
const RECONNECT_WAIT: Duration = Duration::from_secs(30);
const RECONNECT_PROBE_MS: u32 = 150;
const RECONNECT_PROBE_INTERVAL: Duration = Duration::from_millis(500);
/// Follows the shell convention for a process ended by Ctrl-C.
const EXIT_INTERRUPTED: i32 = 130;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Usb,
    Bluetooth,
}

impl Transport {
    fn command(self) -> &'static str {
        match self {
            Transport::Usb => "usb",
            Transport::Bluetooth => "bluetooth",
        }
    }
}

struct Outcome {
    check: String,
    detail: String,
    pass: bool,
}

fn max_touching(frames: &[MacFrame]) -> usize {
    let count = |f: &MacFrame| f.fingers.iter().filter(|c| c.touching()).count();
    frames.iter().map(count).max().unwrap_or(0)
}

/// Measures how far right the finger moved across the one-finger frames.
fn travel(frames: &[MacFrame]) -> (f32, usize) {
    let lone_x = |f: &MacFrame| {
        let mut touching = f.fingers.iter().filter(|c| c.touching());
        let first = touching.next()?;
        touching.next().is_none().then_some(first.x)
    };
    let xs: Vec<f32> = frames.iter().filter_map(lone_x).collect();
    let travel = match (xs.first(), xs.last()) {
        (Some(first), Some(last)) => last - first,
        _ => 0.0,
    };
    (travel, xs.len())
}

fn hold(bridge: &Bridge, fingers: usize) -> Outcome {
    let command = format!("inject {fingers} hold {HOLD_MS}");
    let r = bridge.inject(&command, HOLD_MS);
    let seen = max_touching(&r.frames);
    let latency = r.first_touch;
    let latency = latency.map_or("-".into(), |d| format!("{} ms", d.as_millis()));
    let frames = r.frames.len();
    Outcome {
        check: format!("hold {fingers} finger(s)"),
        detail: format!("max {seen} in {frames} frames, first after {latency}"),
        pass: seen == fingers,
    }
}

/// Passes a long enough swipe that, if counted, moved the pointer.
fn swipe_outcome(r: &Injected, pointer: u32, swallowing: bool) -> Outcome {
    let (travel, frames) = travel(&r.frames);
    let pointer_detail = match swallowing {
        true => format!(", {pointer} pointer events"),
        false => String::new(),
    };
    Outcome {
        check: "swipe 1 finger".into(),
        detail: format!("x travel {travel:+.2} over {frames} frames{pointer_detail}"),
        pass: travel >= MIN_SWIPE_TRAVEL && (!swallowing || pointer > 0),
    }
}

fn swipe(bridge: &Bridge, shield: &Shield) -> Outcome {
    shield.counts.take();
    let r = bridge.inject(&format!("inject 1 swipe {SWIPE_MS}"), SWIPE_MS);
    let (pointer, _, _) = shield.counts.take();
    swipe_outcome(&r, pointer, shield.swallowing())
}

/// Checks that a two-finger swipe reaches applications as scrolling.
fn scroll(bridge: &Bridge, shield: &Shield) -> Outcome {
    shield.counts.take();
    let r = bridge.inject(&format!("inject 2 swipe {SWIPE_MS}"), SWIPE_MS);
    let (_, scroll, gesture) = shield.counts.take();
    let seen = max_touching(&r.frames);
    Outcome {
        check: "scroll 2 fingers".into(),
        detail: format!("{scroll} scroll, {gesture} gesture events, max {seen} fingers"),
        pass: seen == 2 && scroll > 0,
    }
}

/// Drops the Bluetooth link and times how long until touches decode again.
fn reconnect(bridge: &Bridge) -> Outcome {
    let check = "reconnect".to_string();
    if let Err(e) = bridge.send("disconnect") {
        let detail = format!("{}: {e}", bridge.port);
        return Outcome {
            check,
            detail,
            pass: false,
        };
    }
    let start = Instant::now();
    std::thread::sleep(RECONNECT_PROBE_INTERVAL);
    let command = format!("inject 1 hold {RECONNECT_PROBE_MS}");
    while start.elapsed() < RECONNECT_WAIT {
        // rescan to start the device macOS creates for the new link
        bridge.rescan();
        let r = bridge.inject(&command, RECONNECT_PROBE_MS);
        if max_touching(&r.frames) > 0 {
            let secs = start.elapsed().as_secs_f32();
            let detail = format!("touches decode again after {secs:.1} s");
            return Outcome {
                check,
                detail,
                pass: true,
            };
        }
        std::thread::sleep(RECONNECT_PROBE_INTERVAL);
    }
    let detail = format!("no touches within {} s", RECONNECT_WAIT.as_secs());
    Outcome {
        check,
        detail,
        pass: false,
    }
}

fn checks(bridge: &Bridge, transport: Transport, shield: &Shield) -> Vec<Outcome> {
    let mut out: Vec<Outcome> = (1..=MAX_FINGERS).map(|n| hold(bridge, n)).collect();
    out.push(swipe(bridge, shield));
    if shield.swallowing() {
        out.push(scroll(bridge, shield));
    }
    if transport == Transport::Bluetooth {
        out.push(reconnect(bridge));
    }
    out
}

/// Switches to `transport` and runs its checks, named after it.
fn run_transport(
    port: Option<&str>,
    transport: Transport,
    link: &events::Link,
    shield: &Shield,
) -> Vec<Outcome> {
    let mut outcomes = match Bridge::switch(port, transport.command(), link) {
        Ok(bridge) => checks(&bridge, transport, shield),
        Err((check, detail)) => vec![Outcome {
            check: check.into(),
            detail,
            pass: false,
        }],
    };
    for outcome in &mut outcomes {
        outcome.check = format!("{transport:?} {}", outcome.check);
    }
    outcomes
}

fn report(results: &[Outcome]) -> ExitCode {
    println!();
    for r in results {
        let verdict = if r.pass { "PASS" } else { "FAIL" };
        println!("{verdict:4}  {:28} {}", r.check, r.detail);
    }
    let failed = results.iter().filter(|r| !r.pass).count();
    println!("{} checks, {failed} failed", results.len());
    match failed {
        0 => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

/// Raises the shield, with Ctrl-C and termination signals releasing the cursor first.
fn raise_shield() -> Result<Shield, String> {
    ctrlc::set_handler(|| {
        shield::release_for_exit();
        std::process::exit(EXIT_INTERRUPTED);
    })
    .map_err(|e| format!("cannot catch Ctrl-C: {e}"))?;
    Shield::raise()
}

pub fn run(options: SelftestOptions) -> ExitCode {
    if !macos::SUPPORTED {
        eprintln!("padtest selftest: needs macOS because it reads MultitouchSupport");
        return ExitCode::FAILURE;
    }
    let shield = match raise_shield() {
        Ok(shield) => shield,
        Err(e) => {
            eprintln!("padtest selftest: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "input shield: {}",
        match shield.swallowing() {
            true => "cursor held, pointer/scroll/gesture events swallowed",
            false =>
                "only the cursor is held. To block clicks, scrolls and gestures too, \
                      give the terminal Accessibility permission",
        }
    );
    let (tx, rx) = events::queue();
    let link = events::Link { tx, rx };
    let port = options.port.as_deref();
    let repeat = options.repeat;
    let mut results = Vec::new();
    for round in 1..=repeat {
        for &transport in &options.transports {
            let of = if repeat > 1 {
                format!(" (round {round}/{repeat})")
            } else {
                String::new()
            };
            println!("== {transport:?}{of}");
            results.extend(run_transport(port, transport, &link, &shield));
        }
    }
    drop(shield);
    report(&results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::MacFinger;

    fn frame(fingers: &[(i32, f32)]) -> MacFrame {
        let finger = |&(state, x)| MacFinger {
            state,
            x,
            ..MacFinger::default()
        };
        MacFrame {
            frame: 0,
            family: 129,
            device_id: 1,
            ts: 0.0,
            fingers: fingers.iter().map(finger).collect(),
        }
    }

    #[test]
    fn swipe_travel_counts_only_lone_touching_fingers() {
        let frames = vec![
            frame(&[(2, 0.0)]),
            frame(&[(3, 0.3)]),
            frame(&[(4, 0.9), (4, 0.1)]),
            frame(&[(4, 0.6), (7, 0.0)]),
        ];
        assert_eq!(max_touching(&frames), 2);
        let (distance, count) = travel(&frames);
        assert!((distance - 0.3).abs() < 1e-6 && count == 2);
        let injected = Injected {
            frames,
            first_touch: None,
        };
        assert!(swipe_outcome(&injected, 4, true).pass);
        assert!(!swipe_outcome(&injected, 0, true).pass);
        assert!(swipe_outcome(&injected, 0, false).pass);
    }
}
