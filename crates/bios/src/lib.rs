//! What the BIOS and its test program share: calls to the kernel.
//!
//! A kernel call jumps to 0xA0 or 0xB0 with the number of the function in r9;
//! arguments and the result are as for any C function.
//! Source: <https://psx-spx.consoledev.net/kernelbios/>

#![no_std]
#![feature(asm_experimental_arch)]

/// Declares kernel functions as ordinary ones.
macro_rules! calls {
    ($($name:ident = $table:literal $number:literal ($($argument:ident: $kind:ty),*) -> $result:ty;)*) => {
        $(
            core::arch::global_asm!(
                concat!(".section .text.kernel_", stringify!($name), ",\"ax\",@progbits"),
                ".set noreorder",
                concat!(".globl kernel_", stringify!($name)),
                concat!("kernel_", stringify!($name), ":"),
                concat!("li $10, ", $table),
                "jr $10",
                concat!("li $9, ", $number),
                ".set reorder",
            );
            unsafe extern "C" {
                // Not the plain name, which the compiler calls on its own.
                #[link_name = concat!("kernel_", stringify!($name))]
                pub fn $name($($argument: $kind),*) -> $result;
            }
        )*
    };
}

calls! {
    abs = "0xA0" "0x0E" (value: i32) -> i32;
    atoi = "0xA0" "0x10" (text: *const u8) -> i32;
    atol = "0xA0" "0x11" (text: *const u8) -> i32;
    strcat = "0xA0" "0x15" (to: *mut u8, from: *const u8) -> *mut u8;
    strncat = "0xA0" "0x16" (to: *mut u8, from: *const u8, most: usize) -> *mut u8;
    strcmp = "0xA0" "0x17" (a: *const u8, b: *const u8) -> i32;
    strncmp = "0xA0" "0x18" (a: *const u8, b: *const u8, most: usize) -> i32;
    strcpy = "0xA0" "0x19" (to: *mut u8, from: *const u8) -> *mut u8;
    strncpy = "0xA0" "0x1A" (to: *mut u8, from: *const u8, most: usize) -> *mut u8;
    strlen = "0xA0" "0x1B" (text: *const u8) -> usize;
    strchr = "0xA0" "0x1E" (text: *const u8, wanted: u32) -> *const u8;
    strrchr = "0xA0" "0x1F" (text: *const u8, wanted: u32) -> *const u8;
    toupper = "0xA0" "0x25" (letter: u32) -> u32;
    tolower = "0xA0" "0x26" (letter: u32) -> u32;
    bcopy = "0xA0" "0x27" (from: *const u8, to: *mut u8, length: usize) -> *const u8;
    bcmp = "0xA0" "0x29" (a: *const u8, b: *const u8, length: usize) -> i32;
    memcmp = "0xA0" "0x2D" (a: *const u8, b: *const u8, length: usize) -> i32;
    memcpy = "0xA0" "0x2A" (to: *mut u8, from: *const u8, length: usize) -> *mut u8;
    memset = "0xA0" "0x2B" (to: *mut u8, value: u32, length: usize) -> *mut u8;
    memchr = "0xA0" "0x2E" (from: *const u8, wanted: u32, length: usize) -> *const u8;
    rand = "0xA0" "0x2F" () -> u32;
    srand = "0xA0" "0x30" (seed: u32) -> ();
    setjmp = "0xA0" "0x13" (buffer: *mut u32) -> u32;
    longjmp = "0xA0" "0x14" (buffer: *const u32, value: u32) -> ();
    init_timer = "0xB0" "0x02" (number: u32, reload: u32, flags: u32) -> u32;
    get_timer = "0xB0" "0x03" (number: u32) -> u32;
    enable_timer_irq = "0xB0" "0x04" (number: u32) -> u32;
    disable_timer_irq = "0xB0" "0x05" (number: u32) -> u32;
    deliver_event = "0xB0" "0x07" (class: u32, spec: u32) -> ();
    open_event = "0xB0" "0x08" (class: u32, spec: u32, mode: u32, function: usize) -> u32;
    close_event = "0xB0" "0x09" (event: u32) -> u32;
    wait_event = "0xB0" "0x0A" (event: u32) -> u32;
    test_event = "0xB0" "0x0B" (event: u32) -> u32;
    enable_event = "0xB0" "0x0C" (event: u32) -> u32;
    disable_event = "0xB0" "0x0D" (event: u32) -> u32;
    return_from_exception = "0xB0" "0x17" () -> ();
    reset_entry_int = "0xB0" "0x18" () -> u32;
    hook_entry_int = "0xB0" "0x19" (buffer: *const u32) -> ();
    undeliver_event = "0xB0" "0x20" (class: u32, spec: u32) -> ();
    sys_enq_int_rp = "0xC0" "0x02" (priority: u32, element: *mut u32) -> u32;
    sys_deq_int_rp = "0xC0" "0x03" (priority: u32, element: *mut u32) -> u32;
    change_clear_rcnt = "0xC0" "0x0A" (number: u32, on: u32) -> u32;
    open = "0xB0" "0x32" (path: *const u8, mode: u32) -> u32;
    lseek = "0xB0" "0x33" (handle: u32, offset: u32, from: u32) -> u32;
    read = "0xB0" "0x34" (handle: u32, to: *mut u8, length: u32) -> u32;
    write = "0xB0" "0x35" (handle: u32, from: *const u8, length: u32) -> u32;
    close = "0xB0" "0x36" (handle: u32) -> u32;
    format = "0xB0" "0x41" (device: *const u8) -> u32;
    firstfile = "0xB0" "0x42" (path: *const u8, entry: *mut u8) -> *mut u8;
    nextfile = "0xB0" "0x43" (entry: *mut u8) -> *mut u8;
    rename = "0xB0" "0x44" (old: *const u8, new: *const u8) -> u32;
    erase = "0xB0" "0x45" (path: *const u8) -> u32;
    init_card = "0xB0" "0x4A" (pads: u32) -> ();
    start_card = "0xB0" "0x4B" () -> ();
    card_write = "0xB0" "0x4E" (slot: u32, sector: u32, from: *const u8) -> u32;
    card_read = "0xB0" "0x4F" (slot: u32, sector: u32, to: *mut u8) -> u32;
    get_errno = "0xB0" "0x54" () -> u32;
    load_test = "0xA0" "0x41" (path: *const u8, header: *mut u32) -> u32;
    load = "0xA0" "0x42" (path: *const u8, header: *mut u32) -> u32;
    exec = "0xA0" "0x43" (header: *mut u32, first: u32, second: u32) -> u32;
    flush_cache = "0xA0" "0x44" () -> ();
    load_exec = "0xA0" "0x51" (path: *const u8, stack: u32, offset: u32) -> ();
    cd_init = "0xA0" "0x71" () -> ();
    init_pad = "0xB0" "0x12" (first: *mut u8, size: u32, second: *mut u8, other: u32) -> u32;
    start_pad = "0xB0" "0x13" () -> u32;
    stop_pad = "0xB0" "0x14" () -> ();
    pad_init = "0xB0" "0x15" (kind: u32, buttons: *mut u32, a: u32, b: u32) -> u32;
    cd = "0xB0" "0x40" (path: *const u8) -> u32;
    cd_get_lbn = "0xA0" "0xA4" (path: *const u8) -> u32;
    cd_read_sector = "0xA0" "0xA5" (count: u32, sector: u32, to: *mut u8) -> u32;
    bu_init = "0xA0" "0x70" () -> ();
    card_info = "0xA0" "0xAB" (slot: u32) -> u32;
    card_load = "0xA0" "0xAC" (slot: u32) -> u32;
    new_card = "0xB0" "0x50" () -> u32;
    card_status = "0xB0" "0x5C" (slot: u32) -> u32;
    malloc = "0xA0" "0x33" (size: u32) -> u32;
    free = "0xA0" "0x34" (block: u32) -> ();
    calloc = "0xA0" "0x37" (count: u32, size: u32) -> u32;
    realloc = "0xA0" "0x38" (block: u32, size: u32) -> u32;
    init_heap = "0xA0" "0x39" (address: u32, size: u32) -> ();
    kernel_alloc = "0xB0" "0x00" (size: u32) -> u32;
    kernel_free = "0xB0" "0x01" (block: u32) -> ();
    open_thread = "0xB0" "0x0E" (pc: usize, sp: u32, gp: u32) -> u32;
    close_thread = "0xB0" "0x0F" (thread: u32) -> u32;
    change_thread = "0xB0" "0x10" (thread: u32) -> u32;
    get_conf = "0xA0" "0x9D" (events: *mut u32, threads: *mut u32, stack: *mut u32) -> ();
    cd_async_seek = "0xA0" "0x78" (place: *const u8) -> u32;
    cd_async_status = "0xA0" "0x7C" (to: *mut u8) -> u32;
    cd_async_read = "0xA0" "0x7E" (count: u32, to: *mut u8, mode: u32) -> u32;
    cd_async_mode = "0xA0" "0x81" (mode: u32) -> u32;
    cd_int5 = "0xA0" "0x94" (first: *mut u8, second: *mut u8) -> ();
    undelete = "0xB0" "0x46" (path: *const u8) -> u32;
    krom_address = "0xB0" "0x51" (code: u32) -> u32;
    krom_offset = "0xB0" "0x53" (code: u32) -> u32;
    putchar = "0xB0" "0x3D" (letter: u32) -> ();
    puts = "0xB0" "0x3F" (text: *const u8) -> ();
}

/// Prints bytes through the kernel.
pub fn print(text: &[u8]) {
    for &byte in text {
        // SAFETY: printing a byte touches no memory of ours.
        unsafe { putchar(u32::from(byte)) }
    }
}

/// Prints eight hexadecimal digits.
pub fn print_hex(value: u32) {
    for shift in (0..8).rev() {
        print(&[b"0123456789abcdef"[(value >> (4 * shift)) as usize & 0xF]]);
    }
}
