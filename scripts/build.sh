#!/bin/sh
# build and check every target, firmware included
set -eu
cd "$(dirname "$0")/.."

firmware="-p rp2040 --target thumbv6m-none-eabi"

cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
# split the options into words
cargo clippy $firmware --locked -- -D warnings
cargo build --release $firmware --locked
