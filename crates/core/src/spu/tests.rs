use super::*;

/// Puts a looping block of a constant wave at 1000h and starts voice 0 on it.
fn playing(flags: u8) -> (Spu, Irq) {
    let mut spu = Spu::default();
    let mut irq = Irq::default();
    let mut block = [0x77; 16];
    block[0] = 0x00;
    block[1] = flags;
    spu.ram[0x1000..0x1010].copy_from_slice(&block);
    for (offset, value) in [
        (0x00, 0x3FFF),
        (0x02, 0),
        (0x04, 0x1000),
        (0x06, 0x200),
        // Fastest attack, a slow decay that ends at once, then hold.
        (0x08, 0x00FF),
        (0x0A, 0x1FC0),
        (MAIN_VOLUME, 0x3FFF),
        (MAIN_VOLUME + 2, 0x3FFF),
        (CONTROL, CONTROL_ENABLE | CONTROL_UNMUTE),
        (KEY_ON, 1),
    ] {
        spu.write(offset, value, &mut irq);
    }
    (spu, irq)
}

fn run(spu: &mut Spu, irq: &mut Irq, samples: u32) -> Vec<i16> {
    spu.tick(samples * CYCLES_PER_SAMPLE, irq, &mut CdAudio::default());
    spu.take_samples()
}

#[test]
fn gauss_weights_add_up_to_about_one() {
    for n in 0..128 {
        let sum: i32 = [n, 0xFF - n, 0x100 + n, 0x1FF - n]
            .iter()
            .map(|&index| i32::from(GAUSS[index]))
            .sum();
        assert!((0x7F7F..=0x7F81).contains(&sum), "{n}: {sum:#X}");
    }
}

#[test]
fn a_keyed_on_voice_is_heard_on_its_side_only() {
    let (mut spu, mut irq) = playing(BLOCK_LOOP_START | BLOCK_END | BLOCK_REPEAT);
    let samples = run(&mut spu, &mut irq, 100);
    let [left, right] = [samples[198], samples[199]];
    assert!(left > 0x6000, "{left}");
    assert_eq!(right, 0);
    assert_eq!(spu.read(ENDED), 1);
}

#[test]
fn an_end_block_without_repeat_silences_the_voice() {
    let (mut spu, mut irq) = playing(BLOCK_END);
    let samples = run(&mut spu, &mut irq, 100);
    assert_eq!(samples[198], 0);
    assert_eq!(spu.read(0x0C), 0);
}

#[test]
fn key_off_releases_the_envelope() {
    let (mut spu, mut irq) = playing(BLOCK_LOOP_START | BLOCK_END | BLOCK_REPEAT);
    run(&mut spu, &mut irq, 50);
    assert!(spu.read(0x0C) >= 0x7FF0);
    spu.write(KEY_OFF, 1, &mut irq);
    run(&mut spu, &mut irq, 50);
    assert_eq!(spu.read(0x0C), 0);
}

#[test]
fn reading_the_irq_address_raises_the_interrupt_until_disabled() {
    let (mut spu, mut irq) = playing(0);
    spu.write(IRQ_ADDRESS, 0x200, &mut irq);
    spu.write(
        CONTROL,
        CONTROL_ENABLE | CONTROL_UNMUTE | CONTROL_IRQ,
        &mut irq,
    );
    run(&mut spu, &mut irq, 1);
    assert_eq!(irq.status, irq::SPU);
    assert_ne!(spu.read(STATUS) & (1 << 6), 0);
    spu.write(CONTROL, CONTROL_ENABLE, &mut irq);
    assert_eq!(spu.read(STATUS) & (1 << 6), 0);
}

#[test]
fn the_fifo_reaches_sound_ram_in_manual_write_mode() {
    let mut spu = Spu::default();
    let mut irq = Irq::default();
    spu.write(TRANSFER_ADDRESS, 0x200, &mut irq);
    spu.write(FIFO, 0x1234, &mut irq);
    spu.write(FIFO, 0x5678, &mut irq);
    spu.write(CONTROL, MANUAL_WRITE << 4, &mut irq);
    spu.write(TRANSFER_ADDRESS, 0x200, &mut irq);
    assert_eq!(spu.dma_read(&mut irq), 0x5678_1234);
}

#[test]
fn reverb_echoes_the_voices_sent_to_it() {
    let (mut spu, mut irq) = playing(BLOCK_LOOP_START | BLOCK_END | BLOCK_REPEAT);
    // Only the wet signal: the left comb filter reads back the reflection.
    for (register, value) in [
        (2, 0x7FFF),
        (3, 0x7FFF),
        (10, 0x20),
        (12, 0x20),
        (30, 0x7FFF),
    ] {
        spu.write(REVERB_REGISTERS + 2 * register, value, &mut irq);
    }
    spu.write(REVERB_BASE, 0xE000, &mut irq);
    spu.write(REVERB_ON, 1, &mut irq);
    spu.write(REVERB_VOLUME, 0x7FFF, &mut irq);
    spu.write(
        CONTROL,
        CONTROL_ENABLE | CONTROL_UNMUTE | CONTROL_REVERB,
        &mut irq,
    );
    run(&mut spu, &mut irq, 2000);
    assert!(spu.ram[0x70000..].iter().any(|&byte| byte != 0));
}
