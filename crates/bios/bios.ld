/* The 512 KB ROM. Code runs where it is; what it writes is in kernel RAM. */
ENTRY(__reset)

SECTIONS
{
    . = 0xBFC00000;
    .text : {
        KEEP(*(.boot))
    }

    /* Some programs call fixed addresses of a console's ROM (see fixed.rs), so
       the rest of the code lies above the lower ones and below the others. */
    .fixed_070ac 0xBFC070AC : { KEEP(*(.fixed.070ac)) }
    .fixed_07330 0xBFC07330 : { KEEP(*(.fixed.07330)) }

    .code 0xBFC10000 : {
        *(.text .text.*)
        *(.rodata .rodata.*)
        *(.got)
        . = ALIGN(4);
    }

    .fixed_42210 0xBFC42210 : { KEEP(*(.fixed.42210)) }
    .fixed_4fc30 0xBFC4FC30 : { KEEP(*(.fixed.4fc30)) }
    .fixed_4fc60 0xBFC4FC60 : { KEEP(*(.fixed.4fc60)) }
    .fixed_4ff90 0xBFC4FF90 : { KEEP(*(.fixed.4ff90)) }
    .fixed_4fff8 0xBFC4FFF8 : { KEEP(*(.fixed.4fff8)) }
    .fixed_500bc 0xBFC500BC : { KEEP(*(.fixed.500bc)) }
    .fixed_528f4 0xBFC528F4 : { KEEP(*(.fixed.528f4)) }
    .fixed_529c4 0xBFC529C4 : { KEEP(*(.fixed.529c4)) }
    .fixed_52da0 0xBFC52DA0 : { KEEP(*(.fixed.52da0)) }
    .fixed_592e8 0xBFC592E8 : { KEEP(*(.fixed.592e8)) }

    /* The kernel starts with all of its variables zero and sets the others at
       boot, so there is nothing to copy. Below them are the tables of the
       functions (from 200h) and what programs may patch. They end below 75E0h,
       from where cheat programs keep their codes; some games use the memory
       from C000h up. */
    .bss 0x80001000 (NOLOAD) : {
        __bss_start = .;
        *(.sbss .sbss.* .bss .bss.* COMMON)
        . = ALIGN(4);
        __bss_end = .;
    }
    ASSERT(__bss_end <= 0x800075E0, "the kernel does not fit below 0x75E0")

    .data : { *(.data .data.* .sdata .sdata.*) }
    ASSERT(SIZEOF(.data) == 0, "a variable of the kernel does not start at zero")

    /* The characters, where programs read them. */
    .fixed_66000 0xBFC66000 : { KEEP(*(.fixed.66000)) }
    .fixed_69d68 0xBFC69D68 : { KEEP(*(.fixed.69d68)) }
    .fixed_7f8de 0xBFC7F8DE : { KEEP(*(.fixed.7f8de)) }

    /* Fills the image up to its full size. */
    .end 0xBFC7FFFC : AT(0xBFC7FFFC) { LONG(0) }

    /DISCARD/ : { *(.reginfo .MIPS.abiflags .pdr .comment .gnu.attributes) }
}
