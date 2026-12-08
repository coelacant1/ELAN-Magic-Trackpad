//! Sends the gesture engine's output as mouse and keyboard reports.

use bridge_core::ReportSink;
use bridge_core::keys::{KeyMapper, KeyState, Profile, modifier};
use bridge_core::mousekb::{self, keyboard_report, mouse_report};
use embassy_usb::Builder;
use embassy_usb::class::hid::{self, HidWriter};
use embassy_usb::driver::Driver;
use gestures::{MouseReport, Output, Shortcut};

use crate::hid_config;

/// Fits the keyboard report (9 bytes), the longer of the two.
const MAX_PACKET_LEN: usize = 16;

/// Sends reports of up to `N` bytes on a HID interrupt endpoint.
pub struct UsbSink<'d, D: Driver<'d>, const N: usize>(pub HidWriter<'d, D, N>);

impl<'d, D: Driver<'d>, const N: usize> ReportSink for UsbSink<'d, D, N> {
    async fn send(&mut self, report: &[u8]) -> bool {
        self.0.write(report).await.is_ok()
    }
}

pub type MouseKeyboardSink<'d, D> = UsbSink<'d, D, MAX_PACKET_LEN>;

/// Adds the mouse and keyboard interface to `builder`.
pub fn mouse_keyboard_sink<'d, D: Driver<'d>>(
    builder: &mut Builder<'d, D>,
    state: &'d mut hid::State<'d>,
) -> MouseKeyboardSink<'d, D> {
    let config = hid_config(mousekb::REPORT_DESCRIPTOR, None, MAX_PACKET_LEN as u16);
    UsbSink(HidWriter::new(builder, state, config))
}

/// Turns the gesture engine's output into mouse and keyboard reports.
pub struct MouseKeyboard<S: ReportSink> {
    sink: S,
    keys: KeyMapper,
    buttons: u8,
}

impl<S: ReportSink> MouseKeyboard<S> {
    pub fn new(sink: S, profile: Profile) -> Self {
        Self {
            sink,
            keys: KeyMapper::new(profile),
            buttons: 0,
        }
    }

    pub fn set_profile(&mut self, profile: Profile) {
        self.keys.profile = profile;
    }

    pub fn profile(&self) -> Profile {
        self.keys.profile
    }

    pub async fn send(&mut self, output: Output) {
        match output {
            Output::Mouse(mouse) => {
                self.buttons = mouse.buttons;
                self.write(&mouse_report(&mouse)).await;
            }
            Output::Shortcut(Shortcut::ZoomIn) if self.zooms_by_wheel() => {
                self.send_ctrl_wheel(1).await;
            }
            Output::Shortcut(Shortcut::ZoomOut) if self.zooms_by_wheel() => {
                self.send_ctrl_wheel(-1).await;
            }
            Output::Shortcut(shortcut) => {
                for keys in self.keys.reports(shortcut) {
                    self.write(&keyboard_report(&keys)).await;
                }
            }
        }
    }

    /// Windows zooms by Ctrl and wheel, as its touchpad driver does.
    fn zooms_by_wheel(&self) -> bool {
        self.keys.profile == Profile::Windows
    }

    async fn send_ctrl_wheel(&mut self, wheel: i8) {
        let ctrl = KeyState {
            modifiers: modifier::CTRL,
            key: 0,
        };
        let turn = MouseReport {
            buttons: self.buttons,
            wheel,
            ..MouseReport::default()
        };
        self.write(&keyboard_report(&ctrl)).await;
        self.write(&mouse_report(&turn)).await;
        self.write(&keyboard_report(&KeyState::default())).await;
    }

    async fn write(&mut self, report: &[u8]) {
        // ignore a refusal because a lost host holds no button or key
        let _ = self.sink.send(report).await;
    }
}
