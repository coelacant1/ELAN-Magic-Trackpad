//! ELF to UF2 converter and flasher for the Adafruit nRF52 bootloader.

mod elf;
mod reboot;
mod uf2;
mod volume;

use std::fmt::Display;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "usage:
  uf2 convert <elf> <out.uf2>
  uf2 detect                         exit status 0 if the XIAO's UF2 drive is mounted
  uf2 reboot                         ask a running bridge to start the UF2 bootloader
  uf2 flash <elf> [--wait <secs>]    wait for the UF2 drive, then copy the firmware onto it";
const DEFAULT_WAIT: Duration = Duration::from_secs(20);
const UF2_FILE_NAME: &str = "FIRMWARE.UF2";
// copy in pieces because macOS fails one large write
// when the bootloader resets
const COPY_CHUNK_LEN: usize = 4096;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["convert", elf, out] => {
            convert(Path::new(elf)).and_then(|uf2| write(Path::new(out), &uf2))
        }
        ["detect"] => volume::find()
            .map(drop)
            .ok_or_else(|| "no UF2 bootloader drive mounted".into()),
        ["reboot"] => reboot::request_bootloader().and_then(|asked| match asked {
            0 => Err("no bridge serial port found".into()),
            _ => Ok(()),
        }),
        ["flash", elf] => flash(Path::new(elf), DEFAULT_WAIT),
        ["flash", elf, "--wait", secs] => {
            match Duration::try_from_secs_f64(secs.parse().unwrap_or(-1.0)) {
                Ok(wait) => flash(Path::new(elf), wait),
                Err(_) => Err(format!("--wait needs a number of seconds\n\n{USAGE}")),
            }
        }
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("uf2: {error}");
            ExitCode::FAILURE
        }
    }
}

fn at(path: &Path) -> impl Fn(&dyn Display) -> String {
    move |error| format!("{}: {error}", path.display())
}

fn convert(elf: &Path) -> Result<Vec<u8>, String> {
    let bytes = fs::read(elf).map_err(|error| at(elf)(&error))?;
    let segments = elf::load_segments(&bytes).map_err(|error| at(elf)(&error))?;
    Ok(uf2::from_segments(&segments, uf2::FAMILY_NRF52840))
}

fn write(path: &Path, uf2: &[u8]) -> Result<(), String> {
    fs::write(path, uf2).map_err(|error| at(path)(&error))?;
    println!(
        "uf2: wrote {} ({} blocks)",
        path.display(),
        uf2.len() / uf2::BLOCK_LEN
    );
    Ok(())
}

fn flash(elf: &Path, wait: Duration) -> Result<(), String> {
    let uf2 = convert(elf)?;
    if volume::find().is_none() {
        println!("uf2: waiting for the XIAO's UF2 drive. If it doesn't appear, double-tap reset.");
    }
    let volume = volume::wait(wait).ok_or("no nRF52840 UF2 bootloader drive found")?;
    let target = volume.join(UF2_FILE_NAME);
    println!(
        "uf2: copying {} blocks to {}",
        uf2.len() / uf2::BLOCK_LEN,
        target.display()
    );
    let mut file = fs::File::create(&target).map_err(|error| at(&target)(&error))?;
    for chunk in uf2.chunks(COPY_CHUNK_LEN) {
        file.write_all(chunk).map_err(|error| at(&target)(&error))?;
    }
    // expect the drive to vanish because the last block resets the bootloader
    if let Err(error) = file.sync_all() {
        println!(
            "uf2: the drive went away during sync ({error}) because the bootloader restarts itself"
        );
    }
    println!("uf2: done");
    Ok(())
}
