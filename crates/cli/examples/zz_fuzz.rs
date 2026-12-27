use borrowdisc_core::{exe::Exe, sio::button, system::System};
use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut system = System::with_bios(&std::fs::read(&args[1]).unwrap()).unwrap();
    let file = std::fs::read(&args[2]).unwrap();
    let mut exe = Some(Exe::parse(&file).unwrap());
    let press = u16::from_str_radix(&args[3], 16).unwrap();
    let _ = button::CROSS;
    system.bus.sio.set_pad(0, Some(0));
    let mut out = std::io::stdout();
    let mut frames = 0;
    let mut idle = 0;
    while frames < 100_000 && idle < 8000 {
        while exe.is_some() && !system.at_shell_entry() {
            system.step();
        }
        if let Some(exe) = exe.take() {
            system.load_exe(&exe).unwrap();
        }
        system.run_frame();
        frames += 1;
        let text = system.take_tty();
        idle = if text.is_empty() { idle + 1 } else { 0 };
        out.write_all(&text).unwrap();
        // Tap the button once, well after the program has started.
        let held = if frames > 3400 && frames % 600 < 6 { press } else { 0 };
        system.bus.sio.set_pad(0, Some(held));
    }
    eprintln!("frames {frames}");
}
