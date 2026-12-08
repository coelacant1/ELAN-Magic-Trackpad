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
cargo clippy -p platform-nrf52840 $nrf -- -D warnings
cargo clippy -p platform-nrf52840 --features ble $nrf -- -D warnings
