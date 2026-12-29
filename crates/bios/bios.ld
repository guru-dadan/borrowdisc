/* The 512 KB ROM. Code runs where it is; what it writes is in kernel RAM. */
ENTRY(__reset)

SECTIONS
{
    . = 0xBFC00000;
    .text : {
        KEEP(*(.boot))
        *(.text .text.*)
        *(.rodata .rodata.*)
        *(.got)
        . = ALIGN(4);
    }

    /* The kernel starts with all of its variables zero and sets the others at
       boot, so there is nothing to copy. 0x200..0x500 holds the table of A
       functions. */
    .bss 0x80000500 (NOLOAD) : {
        __bss_start = .;
        *(.sbss .sbss.* .bss .bss.* COMMON)
        . = ALIGN(4);
        __bss_end = .;
    }
    ASSERT(__bss_end <= 0x8000E000, "the kernel does not fit below 0xE000")

    .data : { *(.data .data.* .sdata .sdata.*) }
    ASSERT(SIZEOF(.data) == 0, "a variable of the kernel does not start at zero")

    /* Fills the image up to its full size. */
    .end 0xBFC7FFFC : AT(0xBFC7FFFC) { LONG(0) }

    /DISCARD/ : { *(.reginfo .MIPS.abiflags .pdr .comment .gnu.attributes) }
}
