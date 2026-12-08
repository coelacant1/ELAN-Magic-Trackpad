//! Finds the bootloader's mass-storage volume by its INFO_UF2.TXT
//! (Adafruit_nRF52_Bootloader src/usb/uf2/ghostfat.c).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const INFO_FILE: &str = "INFO_UF2.TXT";
const BOARD_MARKERS: &[&str] = &["nRF52840", "XIAO"];
const POLL_INTERVAL: Duration = Duration::from_millis(250);

pub fn find() -> Option<PathBuf> {
    candidate_mount_points()
        .into_iter()
        .find(|dir| is_nrf52840_bootloader(dir))
}

pub fn wait(timeout: Duration) -> Option<PathBuf> {
    let deadline = Instant::now() + timeout;
    loop {
        let volume = find();
        if volume.is_some() || Instant::now() >= deadline {
            return volume;
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

fn is_nrf52840_bootloader(dir: &Path) -> bool {
    let names_board = |info: String| BOARD_MARKERS.iter().any(|marker| info.contains(marker));
    fs::read_to_string(dir.join(INFO_FILE)).is_ok_and(names_board)
}

fn candidate_mount_points() -> Vec<PathBuf> {
    if cfg!(windows) {
        return ('D'..='Z')
            .map(|letter| PathBuf::from(format!("{letter}:\\")))
            .collect();
    }
    let user = std::env::var("USER").unwrap_or_default();
    let parents = [
        "/Volumes".into(),
        format!("/media/{user}"),
        format!("/run/media/{user}"),
        "/media".into(),
    ];
    parents
        .iter()
        .flat_map(|parent| subdirectories(Path::new(parent)))
        .collect()
}

fn subdirectories(dir: &Path) -> Vec<PathBuf> {
    // skip a parent this system lacks or cannot list, and unreadable entries
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect()
}
