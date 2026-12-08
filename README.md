# ELAN-KTH3764AWS-Magic-Trackpad

Firmware that makes the ELAN touchpad of a Dell XPS 15 9520/9530 a standalone USB touchpad.
A Raspberry Pi Pico (RP2040) or a Seeed Studio XIAO nRF52840 reads the touchpad over I2C and
presents it as a USB HID device. The XIAO also has a build that adds Bluetooth LE.
The device reports as an Apple Magic Trackpad 2 on macOS and as a Precision Touchpad on Windows
and Linux.

## Wiring

![Touchpad test pads: INT, SDA, SCL, 3V3, GND](docs/images/hardware.jpg)

Solder to the test pads on the back of the touchpad.
SDA and SCL each need a pull-up resistor to 3V3 (2.2 kohm to 4.7 kohm).
The XIAO also runs without them, on its internal pull-ups, over short wires.

| Touchpad pad | Pico pin | XIAO pin (nRF52840) |
|---|---|---|
| SDA | GP0 | D4 (P0.04) |
| SCL | GP1 | D5 (P0.05) |
| INT (active low) | GP2 | D2 (P0.28) |
| 3V3 | 3V3 | 3V3 |
| GND | GND | GND |

## Build

Install [rustup](https://rustup.rs) and libclang (it generates the Bluetooth radio library's
bindings). rustup reads the pinned toolchain and targets from `rust-toolchain.toml`. Then build,
lint and test everything, firmware included:

```
scripts/build.sh
```

## Flash the Pico

Install [picotool](https://github.com/raspberrypi/picotool). For the first flash, hold BOOTSEL
while plugging in the Pico. Later flashes reboot the running firmware over USB.

```
scripts/picoload.sh
```

Holding the click with four fingers for 3 s also reboots into BOOTSEL.

## Flash the XIAO

For the first flash, double-tap the XIAO's reset button, so its UF2 bootloader shows a drive.
Later flashes ask the running firmware for the bootloader over its serial port.

```
scripts/uf2load.sh
```

For the Bluetooth build, run `scripts/uf2load.sh target/ble/thumbv7em-none-eabihf/release/nrf52840`.

The firmware replaces the SoftDevice that the XIAO ships with, so Arduino or CircuitPython
programs that need it stop working until it is installed again. Holding the click with four
fingers for 3 s also starts the bootloader.

## Use

The firmware starts as a Precision Touchpad, switches to the Magic Trackpad when it detects
macOS and remembers that. The `variant-ptp` feature of a board keeps the Precision Touchpad;
`variant-mac` starts as the Magic Trackpad (over USB it switches back if no Mac sets it up).
The log goes to a USB serial port and to a 921600 baud UART: GP4 on the Pico, D6 on the XIAO.

## Bluetooth

The Bluetooth build uses USB when a computer configures it, and Bluetooth on a battery or a
charger. With no bonded host it advertises as `XPS Touchpad` and its blue LED blinks. It keeps
one bond. To pair another host, hold a finger in each corner of the pad for 5 s, or type `pair`
on the serial console. It is a Magic Trackpad over Bluetooth if the last USB host was a Mac.

## Layout

| Path | Contents |
|---|---|
| `crates/hid-descriptor` | HID report descriptor parser, Precision Touchpad layout |
| `crates/i2c-hid` | HID over I2C host driver (`embedded-hal-async`) |
| `crates/touch` | Touch frames in mm, hybrid report assembly, ELAN pressure and size, palm guard |
| `crates/gestures` | Gesture engine: touch frames to mouse reports and shortcuts |
| `crates/bridge-core` | Variants, host types, boot planning, key mapping, flash records |
| `crates/line-logger` | Log backend shared by the platforms |
| `crates/pad-service` | Pad setup, feature report cache, input report pump, diagnostic console |
| `crates/usb-support` | USB device state, mouse and keyboard reports, serial log and console |
| `crates/usb-transport` | USB device setup and the personality a board runs |
| `crates/ble-hid` | HID over GATT services, host requests, input queue, bond records |
| `crates/personality-ptp` | Precision Touchpad personality: report passthrough, gesture mouse |
| `crates/personality-magic-trackpad` | Magic Trackpad 2 personality: encoder, feature reports |
| `platforms/rp2040` | RP2040 boot requests, logging, flash storage, pin checks, picotool reset |
| `boards/rp2040` | Raspberry Pi Pico firmware |
| `platforms/nrf52840` | nRF52840 boot requests, logging, flash storage, pin checks, I2C fixes |
| `boards/nrf52840` | Seeed Studio XIAO nRF52840 firmware |
| `scripts` | Build and flash commands |
| `crates/fixtures` | Captures from the touchpad, shared by the tests and `padtest` |
| `crates/i2c-mock` | Scripted HID over I2C device with a virtual clock, for the tests |
| `tools/uf2` | ELF to UF2 converter and flasher for the XIAO nRF52840's bootloader |
| `tools/padtest` | End-to-end test over the serial console: `cargo run -p padtest -- --help` |
