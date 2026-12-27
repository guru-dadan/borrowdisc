//! Small hand-assembled programs that exercise CPU behaviour.

use borrowdisc_core::bus::Width;
use borrowdisc_core::exe::{Exe, ExeError};
use borrowdisc_core::system::System;

const BASE: u32 = 0x8001_0000;
const DATA: u32 = 0x8002_0000;

// Register numbers.
const V0: u32 = 2;
const A0: u32 = 4;
const T0: u32 = 8;
const T1: u32 = 9;
const T2: u32 = 10;
const RA: u32 = 31;

const NOP: u32 = 0;

fn r(funct: u32, rd: u32, rs: u32, rt: u32) -> u32 {
    rs << 21 | rt << 16 | rd << 11 | funct
}

fn i(op: u32, rt: u32, rs: u32, imm: i32) -> u32 {
    op << 26 | rs << 21 | rt << 16 | (imm as u32 & 0xFFFF)
}

/// A machine about to run `program`, with t0 pointing at `DATA`.
fn machine(program: &[u32]) -> System {
    let mut system = System::without_bios();
    for (index, &word) in program.iter().enumerate() {
        let address = BASE + 4 * index as u32;
        system.bus.write(address, Width::Word, word).unwrap();
    }
    system.cpu.set_reg(T0 as usize, DATA);
    system.cpu.jump_to(BASE);
    system
}

fn step(system: &mut System, count: usize) {
    for _ in 0..count {
        system.step();
    }
}

fn run(program: &[u32]) -> System {
    let mut system = machine(program);
    step(&mut system, program.len());
    system
}

fn reg(system: &System, index: u32) -> u32 {
    system.cpu.reg(index as usize)
}

/// The ExcCode field of CAUSE.
fn exception_code(system: &System) -> u32 {
    (system.cpu.cop0.cause(false) >> 2) & 0x1F
}

#[test]
fn register_zero_stays_zero() {
    let system = run(&[i(0x09, 0, 0, 5)]);
    assert_eq!(reg(&system, 0), 0);
}

#[test]
fn a_load_is_not_visible_in_its_delay_slot() {
    let mut system = machine(&[
        i(0x23, T1, T0, 0), // lw t1, 0(t0)
        r(0x21, T2, T1, 0), // addu t2, t1, zero
        r(0x21, V0, T1, 0), // addu v0, t1, zero
    ]);
    system.bus.write(DATA, Width::Word, 42).unwrap();
    step(&mut system, 3);
    assert_eq!(reg(&system, T2), 0);
    assert_eq!(reg(&system, V0), 42);
}

#[test]
fn a_write_in_the_delay_slot_beats_the_load() {
    let mut system = machine(&[i(0x23, T1, T0, 0), i(0x09, T1, 0, 7), NOP]);
    system.bus.write(DATA, Width::Word, 42).unwrap();
    step(&mut system, 3);
    assert_eq!(reg(&system, T1), 7);
}

#[test]
fn unaligned_word_load_uses_lwr_and_lwl_back_to_back() {
    let mut system = machine(&[
        i(0x26, T1, T0, 1), // lwr t1, 1(t0)
        i(0x22, T1, T0, 4), // lwl t1, 4(t0)
        NOP,
    ]);
    system.bus.write(DATA, Width::Word, 0x3322_1100).unwrap();
    system
        .bus
        .write(DATA + 4, Width::Word, 0x7766_5544)
        .unwrap();
    step(&mut system, 3);
    assert_eq!(reg(&system, T1), 0x4433_2211);
}

#[test]
fn unaligned_word_store_uses_swr_and_swl() {
    let mut system = machine(&[
        i(0x2E, T1, T0, 1), // swr t1, 1(t0)
        i(0x2A, T1, T0, 4), // swl t1, 4(t0)
    ]);
    system.cpu.set_reg(T1 as usize, 0x4433_2211);
    step(&mut system, 2);
    assert_eq!(system.bus.read(DATA, Width::Word), Ok(0x3322_1100));
    assert_eq!(system.bus.read(DATA + 4, Width::Word), Ok(0x0000_0044));
}

#[test]
fn the_branch_delay_slot_runs_and_the_skipped_code_does_not() {
    let system = run_steps(
        &[
            i(0x04, 0, 0, 2),  // beq zero, zero, +2
            i(0x09, T1, 0, 1), // delay slot
            i(0x09, T2, 0, 1), // skipped
            i(0x09, V0, 0, 1), // target
        ],
        3,
    );
    assert_eq!(reg(&system, T1), 1);
    assert_eq!(reg(&system, T2), 0);
    assert_eq!(reg(&system, V0), 1);
}

fn run_steps(program: &[u32], count: usize) -> System {
    let mut system = machine(program);
    step(&mut system, count);
    system
}

#[test]
fn bltzal_links_even_when_not_taken() {
    let system = run(&[i(0x01, 0x10, 0, 4)]);
    assert_eq!(reg(&system, RA), BASE + 8);
    assert_eq!(system.cpu.pc(), BASE + 4);
}

#[test]
fn division_by_zero_and_overflow_give_hardware_results() {
    for (funct, n, d, hi, lo) in [
        (0x1B, 9, 0, 9, u32::MAX),
        (0x1A, 9, 0, 9, u32::MAX),
        (0x1A, -9i32 as u32, 0, -9i32 as u32, 1),
        (0x1A, 0x8000_0000, u32::MAX, 0, 0x8000_0000),
    ] {
        let mut system = machine(&[r(funct, 0, T1, T2)]);
        system.cpu.set_reg(T1 as usize, n);
        system.cpu.set_reg(T2 as usize, d);
        step(&mut system, 1);
        assert_eq!((system.cpu.hi, system.cpu.lo), (hi, lo), "{n:#x} / {d:#x}");
    }
}

#[test]
fn signed_overflow_traps_and_keeps_the_destination() {
    let mut system = machine(&[r(0x20, V0, T1, T1)]); // add v0, t1, t1
    system.cpu.set_reg(T1 as usize, 0x7FFF_FFFF);
    system.cpu.set_reg(V0 as usize, 5);
    step(&mut system, 1);
    assert_eq!(reg(&system, V0), 5);
    assert_eq!(exception_code(&system), 0x0C);
    assert_eq!(system.cpu.cop0.epc, BASE);
}

#[test]
fn an_exception_in_a_delay_slot_reports_the_branch() {
    let system = run(&[i(0x04, 0, 0, 8), r(0x0C, 0, 0, 0)]); // beq; syscall
    assert_eq!(exception_code(&system), 0x08);
    assert_eq!(system.cpu.cop0.epc, BASE);
    assert_eq!(system.cpu.cop0.cause(false) >> 31, 1);
    // BEV is set after reset.
    assert_eq!(system.cpu.pc(), 0xBFC0_0180);
}

#[test]
fn misaligned_access_records_the_bad_address() {
    let system = run(&[i(0x23, T1, T0, 2)]);
    assert_eq!(exception_code(&system), 0x04);
    assert_eq!(system.cpu.cop0.bad_vaddr, DATA + 2);
}

#[test]
fn isolated_stores_do_not_reach_ram() {
    let mut system = run(&[
        i(0x0F, T1, 0, 1),                             // lui t1, 0x0001 (SR.IsC)
        0x10 << 26 | 0x04 << 21 | T1 << 16 | 12 << 11, // mtc0 t1, sr
        i(0x2B, T0, T0, 0),                            // sw t0, 0(t0)
    ]);
    assert_eq!(system.bus.read(DATA, Width::Word), Ok(0));
}

#[test]
fn a_pending_interrupt_is_taken_when_enabled() {
    let mut system = machine(&[NOP]);
    system.cpu.cop0.write(12, 0x0401); // IM2 and IEc
    system.bus.irq.status = 1;
    system.bus.irq.mask = 1;
    step(&mut system, 1);
    assert_eq!(exception_code(&system), 0x00);
    assert_eq!(system.cpu.cop0.epc, BASE);
    assert_eq!(system.cpu.pc(), 0x8000_0080);
    // The mode stack was pushed, so interrupts are now off.
    assert_eq!(system.cpu.cop0.sr & 0x3F, 0x04);
}

#[test]
fn bios_putchar_and_puts_are_captured() {
    let mut system = machine(&[
        i(0x09, A0, 0, b'H' as i32),
        i(0x09, T1, 0, 0x3D),
        i(0x09, T2, 0, 0xB0),
        r(0x09, RA, T2, 0), // jalr t2
        NOP,
        r(0x21, A0, T0, 0), // addu a0, t0, zero
        i(0x09, T1, 0, 0x3E),
        i(0x09, T2, 0, 0xA0),
        r(0x09, RA, T2, 0),
        NOP,
    ]);
    system
        .bus
        .write(DATA, Width::Word, u32::from_le_bytes(*b"i!\0\0"))
        .unwrap();
    // Each call adds two steps for the `jr ra` stub.
    step(&mut system, 14);
    assert_eq!(system.take_tty(), b"Hi!");
}

#[test]
fn a_ps_exe_is_loaded_and_started() {
    let mut file = vec![0; 0x800];
    file[..8].copy_from_slice(b"PS-X EXE");
    for (offset, value) in [(0x10, BASE), (0x18, BASE), (0x1C, 4), (0x30, DATA)] {
        file[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    file.extend_from_slice(&i(0x09, V0, 0, 3).to_le_bytes());

    let mut system = System::without_bios();
    system.load_exe(&Exe::parse(&file).unwrap()).unwrap();
    step(&mut system, 1);
    assert_eq!(reg(&system, V0), 3);
    assert_eq!(reg(&system, 29), DATA);

    assert_eq!(Exe::parse(&file[..0x802]).unwrap_err(), ExeError::Truncated);
    assert_eq!(Exe::parse(b"nope").unwrap_err(), ExeError::NotAnExe);
}

#[test]
fn the_gte_is_reached_through_coprocessor_2() {
    const COP2: u32 = 0x12;
    const MTC: u32 = 4;
    // Enable COP2 in SR, move t1 to LZCS and read the count back.
    let program = [
        i(0x0F, T2, 0, 0x4000),
        i(0x10, T2, MTC, 0) | 12 << 11,
        i(0x09, T1, 0, 1),
        i(COP2, T1, MTC, 0) | 30 << 11,
        i(COP2, V0, 0, 0) | 31 << 11,
        NOP,
        // SWC2 LZCR to DATA.
        i(0x3A, 31, T0, 0),
    ];
    let system = run(&program);
    assert_eq!(reg(&system, V0), 31);
    let mut system = system;
    assert_eq!(system.bus.read(DATA, Width::Word), Ok(31));
}
