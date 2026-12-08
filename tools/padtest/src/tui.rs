//! The terminal UI's event loop and key handling.

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event as TermEvent, KeyCode, KeyEventKind, KeyModifiers};

use crate::events::{Event, Link};
use crate::model::Model;
use crate::recorder::{LOG_DIR, Recorder};
use crate::{macos, ui};

const MAC_RESCAN_INTERVAL: Duration = Duration::from_secs(2);
const FRAME_INTERVAL: Duration = Duration::from_millis(33);

struct App<'a> {
    model: &'a mut Model,
    link: &'a Link,
    recorder: Recorder,
    last_rescan: Instant,
}

impl App<'_> {
    fn rescan(&mut self) {
        let devices = Event::MacDevices(macos::scan(&self.link.tx));
        let now = Instant::now();
        self.recorder.event(&devices, now);
        self.model.handle(devices, now);
        self.last_rescan = now;
    }

    /// Takes in what arrived since the last frame.
    fn update(&mut self) {
        let now = Instant::now();
        for event in self.link.waiting() {
            self.recorder.event(&event, now);
            self.model.handle(event, now);
        }
        if let Some(position) = macos::cursor() {
            self.recorder.cursor(position, now);
            self.model.cursor_sample(position);
        }
        // rescan until found because the bridge's trackpad appears seconds after plug-in
        let mac = &self.model.mac;
        let due = now.duration_since(self.last_rescan) > MAC_RESCAN_INTERVAL;
        if mac.supported && !mac.listening() && due {
            self.rescan();
        }
        self.model.rec_status = self.recorder.status();
        self.model.rec_last_file = self.recorder.last_file();
    }

    /// Returns false for a key that quits.
    fn key(&mut self, code: KeyCode, modifiers: KeyModifiers) -> io::Result<bool> {
        let dir = Path::new(LOG_DIR);
        match code {
            KeyCode::Char('q') | KeyCode::Esc => return Ok(false),
            KeyCode::Char('c') if modifiers.contains(KeyModifiers::CONTROL) => return Ok(false),
            KeyCode::Char('r') => self.model.reset(),
            KeyCode::Char('p') => self.model.paused = !self.model.paused,
            KeyCode::Char('m') => self.rescan(),
            KeyCode::Char('l') => self.recorder.toggle(dir)?,
            KeyCode::Char(c @ ('0'..='9' | ' ')) => {
                if !self.recorder.active() {
                    self.recorder.toggle(dir)?;
                }
                self.recorder.marker_key(c, Instant::now());
            }
            _ => {}
        }
        Ok(true)
    }
}

/// Shows the UI until quit; restores the terminal on every path.
pub fn run(model: &mut Model, link: &Link, quit: &AtomicBool, record: bool) -> io::Result<()> {
    let mut app = App {
        model,
        link,
        recorder: Recorder::default(),
        last_rescan: Instant::now(),
    };
    if record {
        app.recorder.toggle(Path::new(LOG_DIR))?;
    }
    // restore after a failed start too because raw mode may be on
    let mut terminal = ratatui::try_init().inspect_err(|_| ratatui::restore())?;
    let result = (|| -> io::Result<()> {
        while !quit.load(Ordering::SeqCst) {
            app.update();
            terminal.draw(|f| ui::draw(f, app.model))?;
            if !event::poll(FRAME_INTERVAL)? {
                continue;
            }
            let TermEvent::Key(key) = event::read()? else {
                continue;
            };
            if key.kind == KeyEventKind::Press && !app.key(key.code, key.modifiers)? {
                break;
            }
        }
        Ok(())
    })();
    ratatui::restore();
    result.and(app.recorder.finish())
}
