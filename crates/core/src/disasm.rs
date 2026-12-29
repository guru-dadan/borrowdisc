//! MIPS R3000A instructions as text, for the debugger.
//!
//! Source: <https://psx-spx.consoledev.net/cpuspecifications/>

use crate::inspect::CPU_NAMES;

/// The instruction `opcode` found at `address`.
pub fn disassemble(address: u32, opcode: u32) -> String {
    if opcode == 0 {
        return "nop".into();
    }
    let number = |shift: u32| ((opcode >> shift) & 0x1F) as usize;
    let (op, funct) = (opcode >> 26, opcode & 0x3F);
    let (rs, rt, rd) = (number(21), number(16), number(11));
    let (s, t, d) = (CPU_NAMES[rs], CPU_NAMES[rt], CPU_NAMES[rd]);
    let shift = number(6);
    let immediate = opcode & 0xFFFF;
    let offset = i32::from(opcode as i16);
    let signed = if offset < 0 {
        format!("-0x{:X}", -offset)
    } else {
        format!("0x{offset:X}")
    };
    let branch = address.wrapping_add(4).wrapping_add((offset << 2) as u32);
    let jump = (address.wrapping_add(4) & 0xF000_0000) | ((opcode & 0x03FF_FFFF) << 2);
    let unknown = || format!(".word 0x{opcode:08X}");
    let memory = |name: &str, register: &str| format!("{name} {register}, {signed}({s})");
    match op {
        0x00 => {
            let name = match funct {
                0x00 => "sll",
                0x02 => "srl",
                0x03 => "sra",
                0x04 => "sllv",
                0x06 => "srlv",
                0x07 => "srav",
                0x08 => return format!("jr {s}"),
                0x09 => return format!("jalr {d}, {s}"),
                0x0C => return "syscall".into(),
                0x0D => return "break".into(),
                0x10 => return format!("mfhi {d}"),
                0x11 => return format!("mthi {s}"),
                0x12 => return format!("mflo {d}"),
                0x13 => return format!("mtlo {s}"),
                0x18 => return format!("mult {s}, {t}"),
                0x19 => return format!("multu {s}, {t}"),
                0x1A => return format!("div {s}, {t}"),
                0x1B => return format!("divu {s}, {t}"),
                0x20 => "add",
                0x21 => "addu",
                0x22 => "sub",
                0x23 => "subu",
                0x24 => "and",
                0x25 => "or",
                0x26 => "xor",
                0x27 => "nor",
                0x2A => "slt",
                0x2B => "sltu",
                _ => return unknown(),
            };
            match funct {
                0x00..=0x03 => format!("{name} {d}, {t}, {shift}"),
                0x04..=0x07 => format!("{name} {d}, {t}, {s}"),
                _ => format!("{name} {d}, {s}, {t}"),
            }
        }
        0x01 => {
            let link = if rt & 0x1E == 0x10 { "al" } else { "" };
            let test = if rt & 1 != 0 { "bgez" } else { "bltz" };
            format!("{test}{link} {s}, 0x{branch:08X}")
        }
        0x02 => format!("j 0x{jump:08X}"),
        0x03 => format!("jal 0x{jump:08X}"),
        0x04 => format!("beq {s}, {t}, 0x{branch:08X}"),
        0x05 => format!("bne {s}, {t}, 0x{branch:08X}"),
        0x06 => format!("blez {s}, 0x{branch:08X}"),
        0x07 => format!("bgtz {s}, 0x{branch:08X}"),
        0x08 => format!("addi {t}, {s}, {signed}"),
        0x09 => format!("addiu {t}, {s}, {signed}"),
        0x0A => format!("slti {t}, {s}, {signed}"),
        0x0B => format!("sltiu {t}, {s}, {signed}"),
        0x0C => format!("andi {t}, {s}, 0x{immediate:X}"),
        0x0D => format!("ori {t}, {s}, 0x{immediate:X}"),
        0x0E => format!("xori {t}, {s}, 0x{immediate:X}"),
        0x0F => format!("lui {t}, 0x{immediate:X}"),
        0x10 | 0x12 => {
            let unit = op & 3;
            match rs {
                0x00 => format!("mfc{unit} {t}, ${rd}"),
                0x02 => format!("cfc{unit} {t}, ${rd}"),
                0x04 => format!("mtc{unit} {t}, ${rd}"),
                0x06 => format!("ctc{unit} {t}, ${rd}"),
                0x10.. if unit == 0 && funct == 0x10 => "rfe".into(),
                0x10.. if unit == 2 => format!("cop2 0x{:07X}", opcode & 0x01FF_FFFF),
                _ => unknown(),
            }
        }
        0x20 => memory("lb", t),
        0x21 => memory("lh", t),
        0x22 => memory("lwl", t),
        0x23 => memory("lw", t),
        0x24 => memory("lbu", t),
        0x25 => memory("lhu", t),
        0x26 => memory("lwr", t),
        0x28 => memory("sb", t),
        0x29 => memory("sh", t),
        0x2A => memory("swl", t),
        0x2B => memory("sw", t),
        0x2E => memory("swr", t),
        0x32 => memory("lwc2", &format!("${rt}")),
        0x3A => memory("swc2", &format!("${rt}")),
        _ => unknown(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instructions_read_as_assembly() {
        let at = 0x8001_0000;
        assert_eq!(disassemble(at, 0), "nop");
        assert_eq!(disassemble(at, 0x03E0_0008), "jr ra");
        assert_eq!(disassemble(at, 0x27BD_FFE8), "addiu sp, sp, -0x18");
        assert_eq!(disassemble(at, 0xAFBF_0010), "sw ra, 0x10(sp)");
        assert_eq!(disassemble(at, 0x0C00_4010), "jal 0x80010040");
        assert_eq!(disassemble(at, 0x1440_FFFF), "bne v0, zero, 0x80010000");
        assert_eq!(disassemble(at, 0x3C02_8001), "lui v0, 0x8001");
        assert_eq!(disassemble(at, 0x4200_0010), "rfe");
        assert_eq!(disassemble(at, 0xFFFF_FFFF), ".word 0xFFFFFFFF");
    }
}
