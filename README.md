# ELAN-KTH3764AWS-Magic-Trackpad

Firmware that makes the ELAN touchpad of a Dell XPS 15 9520/9530 a standalone USB touchpad.
A Raspberry Pi Pico (RP2040) reads the touchpad over I2C and presents it as a USB HID device.
The device reports as an Apple Magic Trackpad 2 on macOS and as a Precision Touchpad on Windows
and Linux.

## Wiring

![Touchpad test pads: INT, SDA, SCL, 3V3, GND](docs/images/hardware.jpg)

Solder to the test pads on the back of the touchpad.
SDA and SCL each need a pull-up resistor to 3V3 (2.2 kohm to 4.7 kohm).

| Touchpad pad | Pico pin |
|---|---|
| SDA | GP0 |
| SCL | GP1 |
| INT (active low) | GP2 |
| 3V3 | 3V3 |
| GND | GND |

## Build

Install [rustup](https://rustup.rs). It reads the pinned toolchain and target from
`rust-toolchain.toml`. Then build, lint and test everything, firmware included:

```
scripts/build.sh
```

## Flash

Install [picotool](https://github.com/raspberrypi/picotool). For the first flash, hold BOOTSEL
while plugging in the Pico. Later flashes reboot the running firmware over USB.

```
scripts/picoload.sh
```

Holding the click with four fingers for 3 s also reboots into BOOTSEL.

The firmware starts as a Precision Touchpad and switches to the Magic Trackpad when it detects
macOS. The `variant-ptp` and `variant-mac` features of `boards/rp2040` fix one personality.
The log goes to a USB serial port and to GP4 (UART, 921600 baud).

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
| `crates/personality-ptp` | Precision Touchpad personality: report passthrough, gesture mouse |
| `crates/personality-magic-trackpad` | Magic Trackpad 2 personality: encoder, feature reports |
| `platforms/rp2040` | RP2040 boot requests, logging, flash storage, pin checks, picotool reset |
| `boards/rp2040` | Raspberry Pi Pico firmware |
| `platforms/nrf52840` | nRF52840 boot requests, logging, flash storage, pin checks, I2C fixes |
| `scripts` | Build and flash commands |
| `crates/fixtures` | Captures from the touchpad, shared by the tests |
| `crates/i2c-mock` | Scripted HID over I2C device with a virtual clock, for the tests |
| `tools/uf2` | ELF to UF2 converter and flasher for the XIAO nRF52840's bootloader |
