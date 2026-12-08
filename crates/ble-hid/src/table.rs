//! The attribute tables of the two personalities.
//!
//! The Precision Touchpad has two HID services, like the two interfaces of the USB
//! personality. One has the pad's own descriptor, so Windows and Linux load their Precision
//! Touchpad drivers. The other has the gesture engine's mouse and keyboard for macOS. When
//! both shared one report map, macOS ignored the mouse's motion and buttons. The pad's global
//! items (units) also applied to the mouse collection.
//!
//! Report values that hosts read are stored in the table. TrouBLE 0.8 sends no data from
//! `ReadEvent::accept_unprocessed`. So a fresh value is written to the table first, and the
//! normal read path (with Read Blob) answers.

use bridge_core::mousekb::{self, keyboard_report, mouse_report};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use hid_descriptor::{PtpLayout, ReportKind};
use pad_service::{MAX_FEATURE, PadInfo};
use trouble_host::prelude::*;
use usb_support::MANUFACTURER;

use crate::DEVICE_NAME;
use crate::magic_trackpad;

pub const MAX_ATTRIBUTES: usize = 128;
pub type Table = AttributeTable<'static, CriticalSectionRawMutex, MAX_ATTRIBUTES>;
type ReportBuilder<'a, T> =
    CharacteristicBuilder<'a, 'static, T, CriticalSectionRawMutex, MAX_ATTRIBUTES>;
type Reports<const N: usize> = heapless::Vec<(u8, usize), N>;

const MAX_REPORT_MAP: usize = 512;
const MAX_INPUTS: usize = 8;
const MAX_HID_SERVICES: usize = 3;
const MAX_FEATURES: usize = 24;
const MAX_OUTPUTS: usize = 2;
pub(crate) const MAX_INPUT_LEN: usize = 128;
const VALUE_POOL_LEN: usize = 2048;
/// Stores a value only for short inputs (the battery), which hosts read.
const MAX_STORED_INPUT_LEN: usize = 8;
/// Starts the search for report IDs the pad leaves free.
const FREE_REPORT_ID_SEARCH_START: u8 = 0x20;
const REPORT_REFERENCE_INPUT: u8 = 1;
const REPORT_REFERENCE_OUTPUT: u8 = 2;
const REPORT_REFERENCE_FEATURE: u8 = 3;
/// bcdHID 1.11, no country code, RemoteWake and NormallyConnectable.
static HID_INFORMATION: [u8; 4] = [0x11, 0x01, 0x00, 0x03];
/// Source 2 (USB), then the USB personality's vendor, product and release.
static PTP_PNP_ID: [u8; 7] = [0x02, 0x09, 0x12, 0x01, 0x00, 0x00, 0x02];
/// Source 1 (Bluetooth SIG): Apple 0x004C, Magic Trackpad 2 0x0265, version 0x0110.
static MAGIC_TRACKPAD_PNP_ID: [u8; 7] = [0x01, 0x4C, 0x00, 0x65, 0x02, 0x10, 0x01];
const INITIAL_BATTERY_PERCENT: u8 = 100;

type ReportMap = heapless::Vec<u8, MAX_REPORT_MAP>;

/// Holds the report maps and values that a [`Table`] borrows.
pub struct TableMemory {
    values: [u8; VALUE_POOL_LEN],
    maps: [ReportMap; 2],
}

impl TableMemory {
    pub const fn new() -> Self {
        Self {
            values: [0; VALUE_POOL_LEN],
            maps: [ReportMap::new(), ReportMap::new()],
        }
    }
}

impl Default for TableMemory {
    fn default() -> Self {
        Self::new()
    }
}

/// Adds the GAP and GATT services; call before the HID services.
pub fn add_gap(table: &mut Table) -> Result<(), &'static str> {
    GapConfig::Peripheral(PeripheralConfig {
        name: DEVICE_NAME,
        appearance: &appearance::human_interface_device::TOUCHPAD,
    })
    .build(table)
}

/// Records which handle of the table is which report.
pub struct Hid {
    pub(crate) inputs: heapless::Vec<(u8, Characteristic<[u8]>), MAX_INPUTS>,
    /// Holds (value handle, report ID).
    pub(crate) features: heapless::Vec<(u16, u8), MAX_FEATURES>,
    /// Accepts and ignores these (the Force Touch actuator).
    pub(crate) outputs: heapless::Vec<u16, MAX_OUTPUTS>,
    pub(crate) control_points: heapless::Vec<u16, MAX_HID_SERVICES>,
    mouse_keyboard_ids: Option<(u8, u8)>,
}

impl Hid {
    fn empty(mouse_keyboard_ids: Option<(u8, u8)>) -> Self {
        Self {
            inputs: heapless::Vec::new(),
            features: heapless::Vec::new(),
            outputs: heapless::Vec::new(),
            control_points: heapless::Vec::new(),
            mouse_keyboard_ids,
        }
    }

    /// Returns the characteristic that notifies input report `report_id`.
    pub fn input(&self, report_id: u8) -> Option<&Characteristic<[u8]>> {
        let found = self.inputs.iter().find(|(id, _)| *id == report_id);
        found.map(|(_, characteristic)| characteristic)
    }

    pub(crate) fn feature_at(&self, handle: u16) -> Option<u8> {
        let found = self.features.iter().find(|(at, _)| *at == handle);
        found.map(|&(_, id)| id)
    }

    pub(crate) fn input_at(&self, handle: u16) -> Option<u8> {
        let found = self.inputs.iter().find(|(_, c)| c.handle == handle);
        found.map(|&(id, _)| id)
    }

    /// Returns the mouse and keyboard report IDs, if the table has those.
    pub fn mouse_keyboard_ids(&self) -> Option<(u8, u8)> {
        self.mouse_keyboard_ids
    }

    /// Adds the Precision Touchpad's services to `table`.
    pub fn precision_touchpad(
        table: &mut Table,
        pad: &PadInfo,
        memory: &'static mut TableMemory,
    ) -> Result<Self, &'static str> {
        let layout = &pad.layout;
        let (mouse, keyboard) = free_report_ids(layout).ok_or("no free report ID")?;
        let [pad_map, mouse_keyboard_map] = &mut memory.maps;
        pad_map
            .extend_from_slice(&pad.report_descriptor)
            .map_err(|_| "pad report map too large")?;
        mouse_keyboard_map
            .extend_from_slice(&mousekb::report_descriptor_with_ids(mouse, keyboard))
            .map_err(|_| "mouse/keyboard report map too large")?;
        let mouse_keyboard_inputs = [
            (mouse, mouse_report(&Default::default()).len() - 1),
            (keyboard, keyboard_report(&Default::default()).len() - 1),
        ];

        let mut hid = Self::empty(Some((mouse, keyboard)));
        let mut services = Services {
            table,
            hid: &mut hid,
            pool: &mut memory.values,
        };
        services.add(HidService {
            map: pad_map,
            inputs: &reports_of::<MAX_INPUTS>(layout, ReportKind::Input)?,
            features: &reports_of::<MAX_FEATURES>(layout, ReportKind::Feature)?,
            output: None,
        })?;
        services.add(HidService {
            map: mouse_keyboard_map,
            inputs: &mouse_keyboard_inputs,
            features: &[],
            output: None,
        })?;
        add_device_information(table, &PTP_PNP_ID);
        add_battery(table);
        Ok(hid)
    }

    /// Adds a Magic Trackpad 2's services, in the order of its USB interfaces.
    ///
    /// The descriptors are what macOS's own Bluetooth stack presents for the real device,
    /// and the reports keep the USB format.
    pub fn magic_trackpad(
        table: &mut Table,
        memory: &'static mut TableMemory,
    ) -> Result<Self, &'static str> {
        let features = magic_trackpad::features();
        let [multitouch_map, _] = &mut memory.maps;
        let multitouch_map = magic_trackpad::report_map(multitouch_map, &features)?;
        let multitouch_features: Reports<MAX_FEATURES> = features
            .iter()
            .map(|&(id, len)| (id, usize::from(len)))
            .collect();

        let mut hid = Self::empty(None);
        let mut services = Services {
            table,
            hid: &mut hid,
            pool: &mut memory.values,
        };
        services.add(magic_trackpad::DEVICE_MANAGEMENT)?;
        services.add(HidService {
            map: multitouch_map,
            inputs: &magic_trackpad::MULTITOUCH_INPUTS,
            features: &multitouch_features,
            output: None,
        })?;
        services.add(magic_trackpad::ACTUATOR)?;
        add_device_information(table, &MAGIC_TRACKPAD_PNP_ID);
        add_battery(table);
        Ok(hid)
    }
}

/// Picks two report IDs that the pad does not use.
fn free_report_ids(layout: &PtpLayout) -> Option<(u8, u8)> {
    let kinds = [ReportKind::Input, ReportKind::Output, ReportKind::Feature];
    let mut free = (FREE_REPORT_ID_SEARCH_START..=u8::MAX)
        .filter(|&id| kinds.iter().all(|&kind| layout.report_bits(kind, id) == 0));
    Some((free.next()?, free.next()?))
}

/// Lists (report ID, payload length), leaving out inputs too long to notify.
fn reports_of<const N: usize>(
    layout: &PtpLayout,
    kind: ReportKind,
) -> Result<Reports<N>, &'static str> {
    let mut reports = Reports::new();
    for id in layout.report_ids(kind) {
        let len = layout.report_len(kind, id);
        if kind == ReportKind::Input && len > MAX_INPUT_LEN {
            continue;
        }
        reports.push((id, len)).map_err(|_| "too many reports")?;
    }
    Ok(reports)
}

/// Describes a HID service: report map, (report ID, length) pairs.
pub(crate) struct HidService<'a> {
    pub map: &'static [u8],
    pub inputs: &'a [(u8, usize)],
    pub features: &'a [(u8, usize)],
    pub output: Option<u8>,
}

struct Services<'a> {
    table: &'a mut Table,
    hid: &'a mut Hid,
    /// Holds the part of the value memory that no report has taken.
    pool: &'static mut [u8],
}

impl Services<'_> {
    fn take(&mut self, len: usize) -> Result<&'static mut [u8], &'static str> {
        if len > self.pool.len() {
            return Err("report values exceed the value pool");
        }
        let (taken, rest) = core::mem::take(&mut self.pool).split_at_mut(len);
        self.pool = rest;
        Ok(taken)
    }

    fn add(&mut self, described: HidService<'_>) -> Result<(), &'static str> {
        let inputs = described.inputs.iter();
        let input_stores = inputs.map(|&(id, len)| {
            let stored = if len <= MAX_STORED_INPUT_LEN { len } else { 0 };
            self.take(stored).map(|store| (id, store))
        });
        let input_stores: Result<heapless::Vec<_, MAX_INPUTS>, _> = input_stores.collect();
        let mut feature_stores = heapless::Vec::<_, MAX_FEATURES>::new();
        for &(id, len) in described.features {
            let store = self.take(len.min(MAX_FEATURE))?;
            // ignore a full list because callers pass at most its capacity
            let _ = feature_stores.push((id, store));
        }

        let mut service = self
            .table
            .add_service(Service::new(service::HUMAN_INTERFACE_DEVICE));
        let control_point = add_fixed_characteristics(&mut service, described.map);
        self.hid
            .control_points
            .push(control_point)
            .map_err(|_| "too many HID services")?;
        for (id, store) in input_stores? {
            let input = add_input(&mut service, id, store);
            self.hid
                .inputs
                .push((id, input))
                .map_err(|_| "too many input reports")?;
        }
        for (id, store) in feature_stores {
            let handle = add_feature(&mut service, id, store);
            self.hid
                .features
                .push((handle, id))
                .map_err(|_| "too many feature reports")?;
        }
        if let Some(id) = described.output {
            let handle = add_output(&mut service, id);
            self.hid
                .outputs
                .push(handle)
                .map_err(|_| "too many output reports")?;
        }
        service.build();
        Ok(())
    }
}

type HidServiceBuilder<'a> = ServiceBuilder<'a, 'static, CriticalSectionRawMutex, MAX_ATTRIBUTES>;

/// Adds the information, report map and control point; returns the last's handle.
fn add_fixed_characteristics(service: &mut HidServiceBuilder<'_>, map: &'static [u8]) -> u16 {
    service
        .add_characteristic_ro(characteristic::HID_INFORMATION, &HID_INFORMATION)
        .read_permission(PermissionLevel::EncryptionRequired)
        .build();
    service
        .add_characteristic_ro(characteristic::REPORT_MAP, map)
        .read_permission(PermissionLevel::EncryptionRequired)
        .build();
    service
        .add_characteristic_small(
            characteristic::HID_CONTROL_POINT,
            [CharacteristicProp::WriteWithoutResponse],
            0u8,
        )
        .write_permission(PermissionLevel::EncryptionRequired)
        .build()
        .handle
}

fn add_input(
    service: &mut HidServiceBuilder<'_>,
    report_id: u8,
    store: &'static mut [u8],
) -> Characteristic<[u8]> {
    let mut input = service
        .add_characteristic(
            characteristic::REPORT,
            [CharacteristicProp::Read, CharacteristicProp::Notify],
            heapless::Vec::<u8, MAX_INPUT_LEN>::new(),
            store,
        )
        .read_permission(PermissionLevel::EncryptionRequired)
        .cccd_permission(PermissionLevel::EncryptionRequired);
    add_report_reference(&mut input, report_id, REPORT_REFERENCE_INPUT);
    input.build().to_raw()
}

fn add_feature(
    service: &mut HidServiceBuilder<'_>,
    report_id: u8,
    store: &'static mut [u8],
) -> u16 {
    let mut feature = service
        .add_characteristic(
            characteristic::REPORT,
            [CharacteristicProp::Read, CharacteristicProp::Write],
            heapless::Vec::<u8, MAX_FEATURE>::new(),
            store,
        )
        .read_permission(PermissionLevel::EncryptionRequired)
        .write_permission(PermissionLevel::EncryptionRequired);
    add_report_reference(&mut feature, report_id, REPORT_REFERENCE_FEATURE);
    feature.build().handle
}

fn add_output(service: &mut HidServiceBuilder<'_>, report_id: u8) -> u16 {
    let empty: &'static mut [u8] = &mut [];
    let mut output = service
        .add_characteristic(
            characteristic::REPORT,
            [
                CharacteristicProp::Read,
                CharacteristicProp::Write,
                CharacteristicProp::WriteWithoutResponse,
            ],
            heapless::Vec::<u8, MAX_INPUT_LEN>::new(),
            empty,
        )
        .read_permission(PermissionLevel::EncryptionRequired)
        .write_permission(PermissionLevel::EncryptionRequired);
    add_report_reference(&mut output, report_id, REPORT_REFERENCE_OUTPUT);
    output.build().handle
}

fn add_report_reference<T: AsGatt + ?Sized>(
    characteristic: &mut ReportBuilder<'_, T>,
    report_id: u8,
    kind: u8,
) {
    let permissions = AttPermissions {
        read: PermissionLevel::EncryptionRequired,
        write: PermissionLevel::NotAllowed,
    };
    characteristic.add_descriptor_small(
        descriptors::REPORT_REFERENCE,
        permissions,
        [report_id, kind],
    );
}

fn add_device_information(table: &mut Table, pnp_id: &'static [u8; 7]) {
    let mut service = table.add_service(Service::new(service::DEVICE_INFORMATION));
    service
        .add_characteristic_ro(characteristic::PNP_ID, pnp_id)
        .build();
    service
        .add_characteristic_ro(characteristic::MANUFACTURER_NAME_STRING, MANUFACTURER)
        .build();
    service.build();
}

fn add_battery(table: &mut Table) {
    let mut service = table.add_service(Service::new(service::BATTERY));
    service
        .add_characteristic_small(
            characteristic::BATTERY_LEVEL,
            [CharacteristicProp::Read, CharacteristicProp::Notify],
            INITIAL_BATTERY_PERCENT,
        )
        .build();
    service.build();
}
