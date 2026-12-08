#!/bin/sh
# flash the RP2040 firmware with picotool
set -eu
elf="${1:-$(dirname "$0")/../target/thumbv6m-none-eabi/release/rp2040}"

command -v picotool >/dev/null || { echo "picotool is not installed" >&2; exit 1; }
[ -f "$elf" ] || { echo "$elf wasn't found, so run scripts/build.sh first" >&2; exit 1; }
# load directly if the board is already in BOOTSEL
if picotool info >/dev/null 2>&1; then
    exec picotool load -v -x -t elf "$elf"
fi
# otherwise reboot a running bridge, by each USB ID it can present
# hide the errors of the IDs that are not plugged in
for id in "0x1209 0x0001" "0x1209 0x0002" "0x05ac 0x0265"; do
    if picotool load -v -x -t elf "$elf" -f --vid "${id% *}" --pid "${id#* }" 2>/dev/null; then
        exit 0
    fi
done
echo "No Pico was found. To start its bootloader, hold BOOTSEL while you plug it in." \
    "You can also hold the click with four fingers for 3 s." >&2
exit 1
