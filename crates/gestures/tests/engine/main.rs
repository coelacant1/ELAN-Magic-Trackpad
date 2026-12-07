mod pointer;
mod scroll;
mod swipe;
mod tap;

use gestures::{Config, Engine, MouseReport, Output, Shortcut};
use touch::{Contact, Frame};

const WIDTH_MM: f32 = 150.0;
const HEIGHT_MM: f32 = 89.0;
const START_US: u64 = 1_000_000;
const FRAME_US: u64 = 8_000;
const MS_US: u64 = 1_000;

/// Holds a contact's id, then its x and y in millimeters.
type Touch = (u8, f32, f32);

fn frame_of(fingers: &[Touch], palms: &[Touch], button: bool) -> Frame {
    let contact = |confident| {
        move |&(id, x_mm, y_mm): &Touch| Contact {
            id,
            x_mm,
            y_mm,
            confident,
            ..Contact::default()
        }
    };
    let fingers = fingers.iter().map(contact(true));
    Frame {
        contacts: fingers.chain(palms.iter().map(contact(false))).collect(),
        button,
        ..Frame::default()
    }
}

struct Sim {
    engine: Engine,
    now_us: u64,
}

impl Sim {
    fn new() -> Self {
        Self {
            engine: Engine::new(Config::default(), WIDTH_MM, HEIGHT_MM),
            now_us: START_US,
        }
    }

    fn frame(&mut self, fingers: &[Touch], button: bool) {
        self.frame_with_palms(fingers, &[], button);
    }

    fn frame_with_palms(&mut self, fingers: &[Touch], palms: &[Touch], button: bool) {
        self.now_us += FRAME_US;
        let frame = frame_of(fingers, palms, button);
        self.engine.frame(&frame, self.now_us);
        self.engine.tick(self.now_us);
    }

    fn frames(&mut self, count: usize, fingers: &[Touch]) {
        for _ in 0..count {
            self.frame(fingers, false);
        }
    }

    fn idle(&mut self, ms: u64) {
        for _ in 0..ms {
            self.now_us += MS_US;
            self.engine.tick(self.now_us);
        }
    }

    fn drain(&mut self) -> Vec<Output> {
        std::iter::from_fn(|| self.engine.poll()).collect()
    }
}

fn mouse(outputs: &[Output]) -> impl Iterator<Item = &MouseReport> {
    outputs.iter().filter_map(|output| match output {
        Output::Mouse(report) => Some(report),
        Output::Shortcut(_) => None,
    })
}

fn total(outputs: &[Output], axis: fn(&MouseReport) -> i32) -> i32 {
    mouse(outputs).map(axis).sum()
}

fn dx(outputs: &[Output]) -> i32 {
    total(outputs, |report| report.dx.into())
}

fn wheel(outputs: &[Output]) -> i32 {
    total(outputs, |report| report.wheel.into())
}

fn pan(outputs: &[Output]) -> i32 {
    total(outputs, |report| report.pan.into())
}

fn buttons(outputs: &[Output]) -> Vec<u8> {
    mouse(outputs).map(|report| report.buttons).collect()
}

fn shortcuts(outputs: &[Output]) -> Vec<Shortcut> {
    let shortcut = |output: &Output| match output {
        Output::Shortcut(shortcut) => Some(*shortcut),
        Output::Mouse(_) => None,
    };
    outputs.iter().filter_map(shortcut).collect()
}
