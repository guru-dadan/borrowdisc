//! Headless runner: boots a BIOS and/or a PS-EXE and prints TTY output.
//!
//! Without `--bios` the BIOS comes from the user data folder.

use std::io::Write;
use std::process::ExitCode;

use borrowdisc_core::exe::Exe;
use borrowdisc_core::system::System;
use borrowdisc_data::{BiosChoice, DataDir};

const USAGE: &str = "usage: borrowdisc-cli [--bios FILE | --no-bios] [--exe FILE] [--steps COUNT]";
const DEFAULT_STEPS: u64 = 200_000_000;

#[derive(Default)]
struct Options {
    bios: Option<String>,
    no_bios: bool,
    exe: Option<String>,
    steps: Option<u64>,
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options::default();
    while let Some(flag) = args.next() {
        if flag == "--no-bios" {
            options.no_bios = true;
            continue;
        }
        let value = args.next().ok_or(USAGE)?;
        match flag.as_str() {
            "--bios" => options.bios = Some(value),
            "--exe" => options.exe = Some(value),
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
        BiosChoice::Missing if options.exe.is_some() => Ok(None),
        BiosChoice::Missing => Err(format!("no BIOS found: copy your 512 KB dump to {folder}")),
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
    let file = options.exe.as_deref().map(read).transpose()?;
    let mut exe = match &file {
        Some(file) => Some(Exe::parse(file).map_err(|e| format!("bad PS-EXE: {e:?}"))?),
        None => None,
    };

    let mut stdout = std::io::stdout();
    let steps = options.steps.unwrap_or(DEFAULT_STEPS);
    for _ in 0..steps {
        // With a BIOS, wait for it to set up the kernel before loading.
        if (bios.is_none() || system.at_shell_entry())
            && let Some(exe) = exe.take()
        {
            system
                .load_exe(&exe)
                .map_err(|e| format!("cannot load PS-EXE: {e:?}"))?;
        }
        system.step().map_err(|stop| {
            format!(
                "not implemented: opcode {:#010x} at {:#010x}",
                stop.opcode, stop.pc
            )
        })?;
        let text = system.take_tty();
        if !text.is_empty() {
            stdout
                .write_all(&text)
                .and_then(|()| stdout.flush())
                .map_err(|error| error.to_string())?;
        }
    }
    eprintln!("\nstopped after {steps} steps at {:#010x}", system.cpu.pc());
    Ok(())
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
