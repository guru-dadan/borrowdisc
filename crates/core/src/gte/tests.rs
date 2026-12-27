use super::*;

const SF: u32 = 1 << 19;
const LM: u32 = 1 << 10;

fn pair(low: i16, high: i16) -> u32 {
    u32::from(low as u16) | u32::from(high as u16) << 16
}

/// Identity rotation, screen center (160, 120) and projection distance 200.
fn camera() -> Gte {
    let mut gte = Gte::default();
    gte.write_control(0, pair(0x1000, 0));
    gte.write_control(2, pair(0x1000, 0));
    gte.write_control(4, 0x1000);
    gte.write_control(OFX, 160 << 16);
    gte.write_control(OFY, 120 << 16);
    gte.write_control(H, 200);
    gte
}

#[test]
fn registers_extend_as_the_hardware_does() {
    let mut gte = Gte::default();
    gte.write_data(1, 0x1234_8000);
    assert_eq!(gte.read_data(1), 0xFFFF_8000);
    gte.write_data(OTZ, 0xFFFF_8000);
    assert_eq!(gte.read_data(OTZ), 0x8000);
    gte.write_control(H, 0x8000);
    assert_eq!(gte.read_control(H), 0xFFFF_8000);
}

#[test]
fn writing_sxyp_pushes_the_screen_fifo() {
    let mut gte = Gte::default();
    for value in [1, 2, 3] {
        gte.write_data(SXYP, value);
    }
    assert_eq!(
        [SXY0, SXY1, SXY2, SXYP].map(|n| gte.read_data(n)),
        [1, 2, 3, 3]
    );
}

#[test]
fn color_conversion_expands_and_saturates() {
    let mut gte = Gte::default();
    gte.write_data(IRGB, 0x7FFF);
    assert_eq!(gte.read_data(IR1), 0xF80);
    assert_eq!(gte.read_data(ORGB), 0x7FFF);
    gte.write_data(IR1, 0xFFFF_8000);
    assert_eq!(gte.read_data(ORGB), 0x7FE0);
}

#[test]
fn leading_bits_are_counted_for_both_signs() {
    let mut gte = Gte::default();
    for (value, count) in [(0, 32), (1, 31), (0xFFFF_FFFF, 32), (0x8000_0000, 1)] {
        gte.write_data(LZCS, value);
        assert_eq!(gte.read_data(LZCR), count, "{value:#X}");
    }
}

#[test]
fn flag_summary_follows_the_error_bits() {
    let mut gte = Gte::default();
    gte.write_control(FLAG, 0xFFFF_FFFF);
    assert_eq!(gte.read_control(FLAG), 0xFFFF_F000);
    gte.write_control(FLAG, IR0_SATURATED);
    assert_eq!(gte.read_control(FLAG), IR0_SATURATED);
}

#[test]
fn perspective_transform_projects_to_the_screen() {
    let mut gte = camera();
    gte.write_data(0, pair(100, -50));
    gte.write_data(1, 400);
    gte.execute(SF | 0x01);
    // Half size at twice the projection distance.
    assert_eq!(gte.read_data(SXY2), pair(210, 95));
    assert_eq!(gte.read_data(SZ3), 400);
    assert_eq!(gte.read_control(FLAG), 0);
}

#[test]
fn a_triple_transform_depth_cues_only_the_last_vertex() {
    let mut gte = camera();
    gte.write_control(DQA, 0x100);
    // The first two vertices would push IR0 past 1000h, the last one does not.
    gte.write_data(1, 101);
    gte.write_data(3, 101);
    gte.write_data(5, 4000);
    gte.execute(SF | 0x30);
    assert_eq!(gte.read_control(FLAG) & IR0_SATURATED, 0);
}

#[test]
fn a_vertex_too_close_overflows_the_division() {
    let mut gte = camera();
    gte.write_data(1, 50);
    gte.execute(SF | 0x01);
    assert_eq!(
        gte.read_control(FLAG) & (DIVIDE_OVERFLOW | 1 << 31),
        DIVIDE_OVERFLOW | 1 << 31
    );
}

#[test]
fn division_stays_close_to_the_exact_quotient() {
    let mut gte = Gte::default();
    for (h, sz) in [(200u32, 400u32), (1, 1), (1000, 3000), (0xFFFF, 0xFFFF)] {
        gte.write_control(H, h);
        gte.write_data(SZ3, sz);
        let exact = (i64::from(h) * 0x20000 / i64::from(sz) + 1) / 2;
        assert!((gte.divide() - exact).abs() <= 1, "{h} / {sz}");
    }
}

#[test]
fn nclip_gives_the_sign_of_the_winding() {
    let mut gte = Gte::default();
    for value in [pair(0, 0), pair(10, 0), pair(0, 10)] {
        gte.write_data(SXYP, value);
    }
    gte.execute(0x06);
    assert_eq!(gte.read_data(MAC0), 100);
}

#[test]
fn average_z_scales_the_depths() {
    let mut gte = Gte::default();
    for (register, value) in [(17, 100), (18, 200), (19, 300)] {
        gte.write_data(register, value);
    }
    // One third, in 4.12 fixed point.
    gte.write_control(ZSF3, 0x555);
    gte.execute(SF | 0x2D);
    assert_eq!(gte.read_data(OTZ), 199);
}

#[test]
fn mvmva_adds_the_chosen_translation() {
    let mut gte = camera();
    gte.write_data(0, pair(1, 2));
    gte.write_data(1, 3);
    for (n, value) in [10, 20, 30].into_iter().enumerate() {
        gte.write_control(TRANSLATION + n, value);
    }
    gte.execute(SF | 0x12);
    assert_eq!([25, 26, 27].map(|n| gte.read_data(n)), [11, 22, 33]);
}

#[test]
fn square_keeps_the_fraction_shift() {
    let mut gte = Gte::default();
    gte.write_data(IR1, 0x2000);
    gte.write_data(IR1 + 1, 0xFFFF_F000);
    gte.execute(SF | LM | 0x28);
    assert_eq!(gte.read_data(MAC1), 0x4000);
    assert_eq!(gte.read_data(MAC1 + 1), 0x1000);
}

#[test]
fn depth_cueing_blends_towards_the_far_color() {
    let mut gte = Gte::default();
    gte.write_data(RGBC, 0x2A00_8040);
    // Halfway to black.
    gte.write_data(IR0, 0x800);
    gte.execute(SF | 0x10);
    assert_eq!(gte.read_data(RGB2), 0x2A00_4020);
}
