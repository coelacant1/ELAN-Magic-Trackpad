//! A scripted HID over I2C device with a virtual clock.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

use embedded_hal::digital::ErrorType as PinErrorType;
use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::digital::Wait;
use embedded_hal_async::i2c::{ErrorKind, ErrorType, I2c, Operation};

pub const ADDRESS: u8 = 0x15;
pub const DESCRIPTOR_REGISTER: u16 = 0x0001;
const REPORT_DESCRIPTOR_REGISTER: u16 = 0x0002;
const COMMAND_REGISTER: u16 = 0x0005;
const DATA_REGISTER: u16 = 0x0006;

const OP_RESET: u8 = 1;
const OP_GET_REPORT: u8 = 2;
const OP_SET_REPORT: u8 = 3;
const OP_SET_POWER: u8 = 8;
const EXTENDED_REPORT_ID: u8 = 0x0F;
const NO_DATA: [u8; 2] = [0xFF, 0xFF];
const RESET_ACK: [u8; 2] = [0, 0];
const NS_PER_MS: u32 = 1_000_000;
const NS_PER_US: u32 = 1000;
const MAX_UNTIL_POLLS: u32 = 5_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    SetPower(bool),
    Reset,
    GetReport(u8),
    SetReport { id: u8, data: Vec<u8> },
    InputRead,
}

#[derive(Default)]
pub struct State {
    pub max_input: u16,
    /// Starts as two zero bytes because the probe rejects an empty one.
    pub report_descriptor: Vec<u8>,
    /// Holds reports with their length prefix.
    /// The interrupt is low while any remain.
    pub inputs: VecDeque<Vec<u8>>,
    /// Holds the interrupt low with no input queued.
    pub interrupt_stuck: bool,
    pub features: HashMap<u8, Vec<u8>>,
    /// Maps a report ID to raw replies that include their length prefix.
    /// Each GET_REPORT of that ID consumes one ahead of `features`.
    pub raw_replies: HashMap<u8, VecDeque<Vec<u8>>>,
    /// Counts the upcoming bus operations that fail.
    pub fail_next: u32,
    pub ack_reset: bool,
    /// Queued after RESET, ahead of the ack.
    pub pre_ack: Vec<Vec<u8>>,
    pub events: Vec<Event>,
    pub now_us: u64,
}

pub type Shared = Rc<RefCell<State>>;

pub fn state(max_input: u16) -> Shared {
    Rc::new(RefCell::new(State {
        max_input,
        report_descriptor: vec![0; 2],
        ack_reset: true,
        ..Default::default()
    }))
}

pub fn input(payload: &[u8]) -> Vec<u8> {
    with_length(payload.to_vec())
}

fn with_length(payload: Vec<u8>) -> Vec<u8> {
    let length = (payload.len() + NO_DATA.len()) as u16;
    [length.to_le_bytes().to_vec(), payload].concat()
}

fn copy_clamped(src: &[u8], dst: &mut [u8]) {
    let len = src.len().min(dst.len());
    dst[..len].copy_from_slice(&src[..len]);
}

struct Command<'a> {
    report_id: u8,
    opcode: u8,
    rest: &'a [u8],
}

impl Command<'_> {
    fn parse(written: &[u8]) -> Command<'_> {
        let (id_nibble, opcode) = (written[2] & 0x0F, written[3]);
        if id_nibble == EXTENDED_REPORT_ID {
            Command {
                report_id: written[4],
                opcode,
                rest: &written[5..],
            }
        } else {
            Command {
                report_id: id_nibble,
                opcode,
                rest: &written[4..],
            }
        }
    }
}

impl State {
    fn descriptor(&self) -> Vec<u8> {
        let (length, version) = (30, 0x0100);
        let report_desc_length = self.report_descriptor.len() as u16;
        let (input_register, output_register) = (0x0003, 0x0004);
        let (vendor_id, product_id, version_id) = (0x04F3, 0x3147, 0x0001);
        let words: [u16; 15] = [
            length,
            version,
            report_desc_length,
            REPORT_DESCRIPTOR_REGISTER,
            input_register,
            self.max_input,
            output_register,
            0,
            COMMAND_REGISTER,
            DATA_REGISTER,
            vendor_id,
            product_id,
            version_id,
            0,
            0,
        ];
        words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    fn write(&mut self, written: &[u8]) {
        if u16::from_le_bytes([written[0], written[1]]) != COMMAND_REGISTER {
            return;
        }
        let Command {
            report_id: id,
            opcode,
            rest,
        } = Command::parse(written);
        match opcode {
            OP_SET_POWER => self.events.push(Event::SetPower(written[2] & 1 == 0)),
            OP_RESET => {
                self.events.push(Event::Reset);
                self.inputs.clear();
                self.inputs.extend(self.pre_ack.drain(..));
                if self.ack_reset {
                    self.inputs.push_back(RESET_ACK.to_vec());
                }
            }
            OP_SET_REPORT => {
                // rest: data register, length, [id], payload
                let length = usize::from(u16::from_le_bytes([rest[2], rest[3]]));
                let id_len = usize::from(id != 0);
                let data = rest[4 + id_len..].to_vec();
                assert_eq!(length, 2 + id_len + data.len(), "SET_REPORT length field");
                self.features.insert(id, data.clone());
                self.events.push(Event::SetReport { id, data });
            }
            _ => panic!("unexpected opcode {opcode}"),
        }
    }

    fn read_input(&mut self, dst: &mut [u8]) {
        self.events.push(Event::InputRead);
        let report = self.inputs.pop_front().unwrap_or_else(|| NO_DATA.to_vec());
        copy_clamped(&report, dst);
    }

    fn write_read(&mut self, written: &[u8], dst: &mut [u8]) -> Result<(), ErrorKind> {
        let register = u16::from_le_bytes([written[0], written[1]]);
        let reply = match register {
            DESCRIPTOR_REGISTER if written.len() == 2 => self.descriptor(),
            REPORT_DESCRIPTOR_REGISTER if written.len() == 2 => self.report_descriptor.clone(),
            COMMAND_REGISTER => self.get_report(&Command::parse(written)),
            _ => return Err(ErrorKind::Other),
        };
        copy_clamped(&reply, dst);
        Ok(())
    }

    fn get_report(&mut self, command: &Command) -> Vec<u8> {
        assert_eq!(
            command.opcode, OP_GET_REPORT,
            "only GET_REPORT reads the command register"
        );
        let id = command.report_id;
        self.events.push(Event::GetReport(id));
        let raw_replies = self.raw_replies.entry(id).or_default();
        raw_replies.pop_front().unwrap_or_else(|| {
            let data = self.features.get(&id).cloned().unwrap_or_default();
            with_length([vec![id], data].concat())
        })
    }

    fn is_interrupt_low(&self) -> bool {
        self.interrupt_stuck || !self.inputs.is_empty()
    }
}

pub struct Bus(pub Shared);

impl ErrorType for Bus {
    type Error = ErrorKind;
}

impl I2c for Bus {
    async fn transaction(
        &mut self,
        address: u8,
        ops: &mut [Operation<'_>],
    ) -> Result<(), ErrorKind> {
        let mut state = self.0.borrow_mut();
        if address != ADDRESS || state.fail_next > 0 {
            state.fail_next = state.fail_next.saturating_sub(1);
            return Err(ErrorKind::Other);
        }
        let mut written = Vec::new();
        for op in ops.iter_mut() {
            match op {
                Operation::Write(bytes) => written.extend_from_slice(bytes),
                Operation::Read(dst) if written.is_empty() => state.read_input(dst),
                Operation::Read(dst) => state.write_read(&std::mem::take(&mut written), dst)?,
            }
        }
        if !written.is_empty() {
            state.write(&written);
        }
        Ok(())
    }
}

struct Yield<F> {
    pending_polls: u32,
    ready: F,
}

impl<T, F: FnMut() -> Option<T> + Unpin> Future for Yield<F> {
    type Output = T;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        let is_waiting = self.pending_polls > 0;
        self.pending_polls = self.pending_polls.saturating_sub(1);
        match (self.ready)() {
            Some(value) if !is_waiting => Poll::Ready(value),
            _ => {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        }
    }
}

pub struct Interrupt(pub Shared);

impl Interrupt {
    /// Yields once first, so a select always polls its other side.
    async fn wait_for(&mut self, low: bool) -> Result<(), core::convert::Infallible> {
        let state = self.0.clone();
        let ready = move || (state.borrow().is_interrupt_low() == low).then_some(());
        Yield {
            pending_polls: 1,
            ready,
        }
        .await;
        Ok(())
    }
}

impl PinErrorType for Interrupt {
    type Error = core::convert::Infallible;
}

impl Wait for Interrupt {
    async fn wait_for_high(&mut self) -> Result<(), Self::Error> {
        self.wait_for(false).await
    }

    async fn wait_for_low(&mut self) -> Result<(), Self::Error> {
        self.wait_for(true).await
    }

    async fn wait_for_rising_edge(&mut self) -> Result<(), Self::Error> {
        self.wait_for(false).await
    }

    async fn wait_for_falling_edge(&mut self) -> Result<(), Self::Error> {
        self.wait_for(true).await
    }

    async fn wait_for_any_edge(&mut self) -> Result<(), Self::Error> {
        self.wait_for(true).await
    }
}

/// Stays pending one poll per started millisecond, then advances the virtual clock.
/// A timeout therefore races a select's other side fairly.
pub struct Delay(pub Shared);

impl DelayNs for Delay {
    async fn delay_ns(&mut self, ns: u32) {
        Yield {
            pending_polls: ns.div_ceil(NS_PER_MS),
            ready: || Some(()),
        }
        .await;
        self.0.borrow_mut().now_us += u64::from(ns / NS_PER_US);
    }
}

/// Polls `condition` until it holds; panics if it never does.
pub async fn until(mut condition: impl FnMut() -> bool + Unpin) {
    let mut polls = 0;
    let ready = move || {
        polls += 1;
        assert!(polls < MAX_UNTIL_POLLS, "condition never became true");
        condition().then_some(())
    };
    Yield {
        pending_polls: 0,
        ready,
    }
    .await
}
