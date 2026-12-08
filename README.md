# ELAN-KTH3764AWS-Magic-Trackpad

This firmware turns the ELAN touchpad of a Dell XPS 15 9520/9530 into a standalone USB touchpad.
It runs on a Raspberry Pi Pico (RP2040) or a Seeed Studio XIAO nRF52840. The board reads the
touchpad over I2C and presents it as a USB HID device. You can also build the XIAO firmware with
Bluetooth LE. If the firmware detects macOS, it'll show up as an Apple Magic Trackpad 2. Otherwise
it'll show up as a Precision Touchpad, which works with Windows and Linux.

## Wiring

![Touchpad test pads: INT, SDA, SCL, 3V3, GND](docs/images/hardware.jpg)

Solder your wires to the test pads on the back of the touchpad. You need a pull-up resistor
(2.2 kohm to 4.7 kohm) from SDA to 3V3 and another from SCL to 3V3. If your wires are short, the
XIAO also works without them because it uses its internal pull-ups.

| Touchpad pad | Pico pin | XIAO pin (nRF52840) |
|---|---|---|
| SDA | GP0 | D4 (P0.04) |
| SCL | GP1 | D5 (P0.05) |
| INT (active low) | GP2 | D2 (P0.28) |
| 3V3 | 3V3 | 3V3 |
| GND | GND | GND |

## Build

Install [rustup](https://rustup.rs) and libclang, which generates the bindings for the Bluetooth
radio library. rustup will read the pinned toolchain and targets from `rust-toolchain.toml`.
Then you can build and check everything (firmware included):

```
scripts/build.sh
```

## Flash the Pico

First install [picotool](https://github.com/raspberrypi/picotool). To flash the Pico for the first
time, hold BOOTSEL while you plug it in. After that, you can flash without holding BOOTSEL.

```
scripts/picoload.sh
```

You can also start the bootloader by holding the click with four fingers for 3 s.

## Flash the XIAO

To flash the XIAO for the first time, double-tap its reset button, and it'll show up as a drive.
After that, you can flash without touching the button. To flash the Bluetooth build, run the second
command instead:

```
scripts/uf2load.sh
scripts/uf2load.sh target/ble/thumbv7em-none-eabihf/release/nrf52840
```

When you flash the XIAO, you replace its SoftDevice (Nordic's radio firmware). Arduino and
CircuitPython programs that need it won't work until you install it again. You can also start the
bootloader by holding the click with four fingers for 3 s.

## Use

The first time, the firmware starts as a Precision Touchpad. If it detects macOS, it'll switch to
a Magic Trackpad and save that for the next start. To keep it a Precision Touchpad, build your
board with the `variant-ptp` feature. If you build with `variant-mac`, it'll start as a Magic
Trackpad. Over USB, it'll still switch back if no Mac sets it up. It writes a log to a USB serial
port and to a UART (a serial pin) at 921600 baud. The UART is GP4 on the Pico and D6 on the XIAO.

## Bluetooth

If a computer configures the Bluetooth build over USB, it'll use USB. When it's running on a
battery or a charger, it'll use Bluetooth. If no host is bonded, it'll show up as an
`XPS Touchpad` and blink the blue LED. It only keeps one bond (the saved pairing with a host),
so pairing another host replaces it. To pair another host, hold a finger in each corner of the pad
for 5 s. You can also pair by typing `pair` on the serial console. If the last USB host was a Mac,
it'll show up as a Magic Trackpad over Bluetooth. Otherwise it'll show up as a Precision Touchpad.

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
| `platforms/rp2040`, `platforms/nrf52840` | Boot, logging, storage and pin checks of each chip |
| `boards/rp2040`, `boards/nrf52840` | Firmware for the Raspberry Pi Pico and the XIAO nRF52840 |
| `scripts` | Build and flash commands |
| `crates/fixtures` | Captures from the touchpad, shared by the tests and `padtest` |
| `crates/i2c-mock` | Scripted HID over I2C device with a virtual clock, for the tests |
| `tools/uf2` | ELF to UF2 converter and flasher for the XIAO nRF52840's bootloader |
| `tools/padtest` | End-to-end test over the serial console: `cargo run -p padtest -- --help` |
