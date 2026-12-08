#!/bin/sh
# build and check every target, firmware included
set -eu
cd "$(dirname "$0")/.."

firmware="-p rp2040 --target thumbv6m-none-eabi"
nrf="--target thumbv7em-none-eabihf --locked"

cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
# split the options into words
cargo clippy $firmware --locked -- -D warnings
cargo build --release $firmware --locked
cargo clippy -p nrf52840 $nrf -- -D warnings
cargo build --release -p nrf52840 $nrf
# build Bluetooth apart, so the USB image stays in place
bluetooth="-p nrf52840 --no-default-features --features ble,usb-log"
bluetooth_dir="${CARGO_TARGET_DIR:-target}/ble"
cargo clippy $bluetooth $nrf --target-dir "$bluetooth_dir" -- -D warnings
cargo build --release $bluetooth $nrf --target-dir "$bluetooth_dir"
