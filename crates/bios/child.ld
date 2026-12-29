/* The program that exectest starts, away from where exectest itself is.
   A PS-EXE: a header of 2 KB, then the program as it lies in memory. */
ENTRY(__start)

SECTIONS
{
    .header 0x8003F800 : {
        BYTE(0x50) BYTE(0x53) BYTE(0x2D) BYTE(0x58) /* "PS-X" */
        BYTE(0x20) BYTE(0x45) BYTE(0x58) BYTE(0x45) /* " EXE" */
        LONG(0) LONG(0)
        LONG(__start)                /* 0x10: entry */
        LONG(0)                      /* 0x14: gp */
        LONG(0x80040000)             /* 0x18: load address */
        LONG(__end - 0x80040000)     /* 0x1C: size */
        . = ADDR(.header) + 0x800;
    }
    .text 0x80040000 : {
        KEEP(*(.start))
        *(.text .text.*)
        *(.rodata .rodata.*)
        *(.data .data.* .sdata .sdata.*)
        *(.got)
        *(.sbss .sbss.* .bss .bss.* COMMON)
        . = ALIGN(2048);
        __end = .;
    }
    /DISCARD/ : { *(.reginfo .MIPS.abiflags .pdr .comment .gnu.attributes) }
}
