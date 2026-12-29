//! Headless runner: boots a BIOS and/or a PS-EXE and prints TTY output.
//!
//! Without `--bios` the BIOS comes from the user data folder.

use std::io::Write;
use std::process::ExitCode;

use borrowdisc_core::exe::Exe;
use borrowdisc_core::gpu::Frame;
use borrowdisc_core::spu::SAMPLE_RATE;
use borrowdisc_core::system::System;
use borrowdisc_data::{BiosChoice, DataDir, open_disc};

const USAGE: &str = "usage: borrowdisc-cli [--bios FILE | --no-bios] [--exe FILE] [--disc FILE.cue] [--skip-intro] [--steps COUNT] [--screenshot FILE.ppm] [--audio FILE.wav]";
const DEFAULT_STEPS: u64 = 200_000_000;

#[derive(Default)]
struct Options {
    bios: Option<String>,
    no_bios: bool,
    skip_intro: bool,
    exe: Option<String>,
    disc: Option<String>,
    steps: Option<u64>,
    screenshot: Option<String>,
    audio: Option<String>,
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options::default();
    while let Some(flag) = args.next() {
        if flag == "--no-bios" {
            options.no_bios = true;
            continue;
        }
        if flag == "--skip-intro" {
            options.skip_intro = true;
            continue;
        }
        let value = args.next().ok_or(USAGE)?;
        match flag.as_str() {
            "--bios" => options.bios = Some(value),
            "--exe" => options.exe = Some(value),
            "--disc" => options.disc = Some(value),
            "--screenshot" => options.screenshot = Some(value),
            "--audio" => options.audio = Some(value),
            "--steps" => options.steps = Some(value.parse().map_err(|_| USAGE)?),
            _ => return Err(USAGE.into()),
        }
    }
    if options.no_bios && (options.bios.is_some() || options.exe.is_none()) {
        return Err(USAGE.into());
    }
    Ok(options)
}

fn read(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| format!("{path}: {error}"))
}

/// The BIOS to boot: the one given, else the one in the data folder. `None`
/// runs without a BIOS, which only works for a PS-EXE.
fn find_bios(options: &Options) -> Result<Option<String>, String> {
    if options.no_bios || options.bios.is_some() {
        return Ok(options.bios.clone());
    }
    let data = DataDir::default_location().ok_or("cannot find your documents folder")?;
    let fail = |error| format!("{}: {error}", data.root().display());
    data.create().map_err(fail)?;
    let folder = data.bios_dir();
    let folder = folder.display();
    match data.bios().map_err(fail)? {
        BiosChoice::Found(path) => Ok(Some(path.to_string_lossy().into_owned())),
        BiosChoice::BuiltIn if options.exe.is_some() => Ok(None),
        BiosChoice::BuiltIn => Err(format!("no BIOS found: copy your 512 KB dump to {folder}")),
        BiosChoice::Ambiguous(names) => Err(format!(
            "several BIOS files in {folder} ({}): set `bios` in settings.ini",
            names.join(", ")
        )),
    }
}

fn run(options: Options) -> Result<(), String> {
    let bios = find_bios(&options)?;
    let mut system = match &bios {
        Some(path) => System::with_bios(&read(path)?).map_err(|e| format!("{path}: {e:?}"))?,
        None => System::without_bios(),
    };
    system.skip_intro = options.skip_intro;
    system.bus.sio.set_pad(0, Some(0));
    if let Some(path) = &options.disc {
        system.bus.cdrom.load(Some(open_disc(path.as_ref())?));
    }
    let file = options.exe.as_deref().map(read).transpose()?;
    let mut exe = match &file {
        Some(file) => Some(Exe::parse(file).map_err(|e| format!("bad PS-EXE: {e:?}"))?),
        None => None,
    };

    let mut stdout = std::io::stdout();
    let steps = options.steps.unwrap_or(DEFAULT_STEPS);
    let mut audio = Vec::new();
    for _ in 0..steps {
        // With a BIOS, wait for it to set up the kernel before loading.
        if (bios.is_none() || system.at_shell_entry())
            && let Some(exe) = exe.take()
        {
            system
                .load_exe(&exe)
                .map_err(|e| format!("cannot load PS-EXE: {e:?}"))?;
        }
        system.step();
        if options.audio.is_some() {
            audio.append(&mut system.bus.spu.take_samples());
        }
        let text = system.take_tty();
        if !text.is_empty() {
            stdout
                .write_all(&text)
                .and_then(|()| stdout.flush())
                .map_err(|error| error.to_string())?;
        }
    }
    eprintln!(
        "\nstopped at {:#010x} after {} frames",
        system.cpu.pc(),
        system.bus.gpu.frames()
    );
    if let Some(path) = &options.screenshot {
        save_ppm(path, &system.bus.gpu.frame()).map_err(|error| format!("{path}: {error}"))?;
    }
    if let Some(path) = &options.audio {
        save_wav(path, &audio).map_err(|error| format!("{path}: {error}"))?;
    }
    Ok(())
}

/// Writes 16-bit stereo samples at the SPU's rate.
fn save_wav(path: &str, samples: &[i16]) -> std::io::Result<()> {
    let size = 2 * samples.len() as u32;
    let mut file = b"RIFF".to_vec();
    file.extend_from_slice(&(36 + size).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    for value in [16, 0x0002_0001, SAMPLE_RATE, 4 * SAMPLE_RATE, 0x0010_0004] {
        file.extend_from_slice(&value.to_le_bytes());
    }
    file.extend_from_slice(b"data");
    file.extend_from_slice(&size.to_le_bytes());
    file.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
    std::fs::write(path, file)
}

fn save_ppm(path: &str, frame: &Frame) -> std::io::Result<()> {
    let mut file = format!("P6\n{} {}\n255\n", frame.width, frame.height).into_bytes();
    for pixel in frame.rgba.as_chunks::<4>().0 {
        file.extend_from_slice(&pixel[..3]);
    }
    std::fs::write(path, file)
}

fn main() -> ExitCode {
    match parse(std::env::args().skip(1)).and_then(run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
