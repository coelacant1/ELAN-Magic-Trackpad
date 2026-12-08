#!/bin/sh
# flash the XIAO nRF52840 firmware through its UF2 bootloader
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
elf="${1:-$root/target/thumbv7em-none-eabihf/release/nrf52840}"

uf2() {
    cargo run -q --release --locked --manifest-path "$root/Cargo.toml" -p uf2 -- "$@"
}

# ask a running bridge, unless the drive is already there
if ! uf2 detect 2>/dev/null; then
    # continue because flash waits for a double-tap of reset
    uf2 reboot || true
fi
# UF2_WAIT sets how many seconds to wait for the drive
uf2 flash "$elf" --wait "${UF2_WAIT:-20}"
