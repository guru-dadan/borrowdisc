//! Forgetting what the instruction cache holds, after code was put in memory.
//! Sources: <https://psx-spx.consoledev.net/memorycontrol/> (the tags and the
//! configuration register) and
//! <https://psx-spx.consoledev.net/cpuspecifications/> (isolating the cache).
//!
//! It runs from the ROM, which is not cached, and keeps to registers: while the
//! cache is isolated, loads and stores do not reach memory.
//!
//! UNVERIFIED on a console.

core::arch::global_asm!(
    ".section .text.flush_cache,\"ax\",@progbits",
    ".set noreorder",
    ".globl __flush_cache",
    "__flush_cache:",
    "mfc0 $8, $12", // The status, to restore it.
    "lui $9, 0xFFFE",
    "lw $10, 0x130($9)", // The configuration, likewise.
    "lui $12, 1",        // Isolate the cache; interrupts are off with it.
    "li $14, 0x1000",    // The size of the cache.
    // Tag test mode: writing zero clears the tag of a line.
    "li $11, 0x804",
    "sw $11, 0x130($9)",
    "mtc0 $12, $12",
    "nop",
    "li $13, 0",
    "1:",
    "sw $0, 0($13)",
    "addiu $13, $13, 16",
    "bne $13, $14, 1b",
    "nop",
    // Then the words themselves.
    "mtc0 $0, $12",
    "nop",
    "li $11, 0x800",
    "sw $11, 0x130($9)",
    "mtc0 $12, $12",
    "nop",
    "li $13, 0",
    "2:",
    "sw $0, 0($13)",
    "addiu $13, $13, 4",
    "bne $13, $14, 2b",
    "nop",
    "mtc0 $0, $12",
    "nop",
    "sw $10, 0x130($9)",
    "mtc0 $8, $12",
    "nop",
    "jr $31",
    "nop",
    ".set reorder",
);

unsafe extern "C" {
    pub fn __flush_cache();
}
