//! `MouseKeyboard` against a sink that records the reports.

use bridge_core::ReportSink;
use bridge_core::keys::{Profile, code, modifier};
use bridge_core::mousekb::{REPORT_ID_KEYBOARD, REPORT_ID_MOUSE};
use embassy_futures::block_on;
use gestures::{MouseReport, Output, Shortcut, buttons};
use usb_support::MouseKeyboard;

#[derive(Default)]
struct Recorder(Vec<Vec<u8>>);

impl ReportSink for &mut Recorder {
    async fn send(&mut self, report: &[u8]) -> bool {
        self.0.push(report.to_vec());
        true
    }
}

fn keyboard(modifiers: u8, key: u8) -> Vec<u8> {
    vec![REPORT_ID_KEYBOARD, modifiers, 0, key, 0, 0, 0, 0, 0]
}

fn zoom_in_while_dragging(profile: Profile) -> Vec<Vec<u8>> {
    let mut sent = Recorder::default();
    let mut mouse_keyboard = MouseKeyboard::new(&mut sent, profile);
    let drag = MouseReport {
        buttons: buttons::LEFT,
        ..MouseReport::default()
    };
    block_on(mouse_keyboard.send(Output::Mouse(drag)));
    block_on(mouse_keyboard.send(Output::Shortcut(Shortcut::ZoomIn)));
    sent.0.split_off(1)
}

#[test]
fn windows_zooms_by_ctrl_and_wheel_and_keeps_the_button_held() {
    let wheel_up = vec![REPORT_ID_MOUSE, buttons::LEFT, 0, 0, 0, 0, 1, 0];
    assert_eq!(
        zoom_in_while_dragging(Profile::Windows),
        [keyboard(modifier::CTRL, 0), wheel_up, keyboard(0, 0)]
    );
    assert_eq!(
        zoom_in_while_dragging(Profile::Mac),
        [keyboard(modifier::GUI, code::EQUAL), keyboard(0, 0)]
    );
}
