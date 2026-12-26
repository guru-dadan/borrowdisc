fn main() {
    println!(
        "BorrowDisc {} (CPU clock {} Hz). Emulation is not implemented yet.",
        env!("CARGO_PKG_VERSION"),
        borrowdisc_core::CPU_CLOCK_HZ
    );
}
