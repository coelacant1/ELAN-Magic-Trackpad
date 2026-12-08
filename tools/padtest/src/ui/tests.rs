use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::*;
use crate::events::{Event, MacDevice, MacFinger, MacFrame};
use crate::macos::OUR_FAMILY;

fn render(model: &Model, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| draw(f, model)).unwrap();
    let cells = terminal.backend().buffer().content();
    cells.iter().map(|cell| cell.symbol()).collect()
}

fn live_model() -> Model {
    let mut model = Model::new(true);
    let now = Instant::now();
    let line = |text: &str| Event::Line(format!("[ 1.0 {text}"));
    let device = MacDevice {
        device_id: 1,
        family: OUR_FAMILY,
        built_in: false,
        surface_mm: Some((149.6, 88.6)),
        ours: true,
    };
    let finger = |identifier, x, y| MacFinger {
        identifier,
        state: 4,
        x,
        y,
        size: 0.5,
        major: 9.0,
        minor: 7.0,
        angle: 0.3,
    };
    let frame = MacFrame {
        frame: 7,
        family: OUR_FAMILY,
        device_id: 1,
        ts: 0.0,
        fingers: vec![finger(1, 0.6, 0.7), finger(2, 0.3, 0.05)],
    };
    for event in [
        Event::SerialOpen("/dev/cu.usbmodemTEST".into()),
        line("INFO  pad_service] raw +0000: 04 03 4d 0b 26 03 4e e6 02 81 26 77"),
        line("INFO  pad_service] raw +0000: 04 12 ef 05 9c 0a 4e e6 00 81 15 ff"),
        line("WARN  pad_service] something"),
        Event::MacDevices(vec![device]),
        Event::MacFrame(frame),
    ] {
        model.handle(event, now);
    }
    model
}

#[test]
fn renders_live_and_tiny() {
    let model = live_model();
    let screen = render(&model, 160, 50);
    for text in [
        "CLICK",
        "PALM",
        "macOS decodes: 2 contact(s)",
        "[x] macOS count = pad count",
        "17 deg",
        "something",
    ] {
        assert!(screen.contains(text), "{text}");
    }
    render(&model, 20, 5);
    render(&model, 1, 1);
}
