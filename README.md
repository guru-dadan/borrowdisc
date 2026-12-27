# BorrowDisc

A PS1 emulator with full lid control, written in Rust.

## Goal

Open the lid, swap the disc, and close it again, just like on the
real console. This makes it possible to use discs that need a swap,
such as cheat discs.

## System requirements

| System | Minimum | Notes |
|---|---|---|
| Windows | Windows 10, 64-bit | Updating from the app needs version 1803 or newer. Windows 7 and 8 are not supported. |
| Linux | 64-bit (x86_64) with glibc 2.35, such as Ubuntu 22.04 | Needs a desktop session and fontconfig. Updating needs `curl`. |
| macOS | macOS 11 (Apple Silicon) | |
| macOS (Intel) | macOS 10.12 | |

The window also needs a graphics card with DirectX 12, Vulkan, Metal or
OpenGL support.

## Install and update (Windows)

From the Releases page, run `BorrowDisc-Setup-x.y.z.exe`. To update, run
the newer installer, or close BorrowDisc and extract
`BorrowDisc-Update-x.y.z.zip` into `%LOCALAPPDATA%\Programs\BorrowDisc`.

BorrowDisc checks GitHub for a newer release when it starts, and when you
click **Check for updates**. The **Update** button downloads the new version: on Windows it starts the
installer, on Linux and macOS it replaces the program files and restarts.
Nothing is installed without that click. Linux needs `curl`.

## Linux and macOS

Extract the `.tar.gz` for your system into a folder you can write to and
run `borrowdisc-gui`. The macOS archives are not signed, so macOS may
block them the first time.

## Games and BIOS

BorrowDisc does not include or share any games or BIOS files.
Use discs and files you own.

On first start BorrowDisc asks where to keep your settings, BIOS and
saves. The suggestion is `BorrowDisc` in your documents folder. Copy your
BIOS dump into its `bios` folder.

## License

GPL-3.0

BorrowDisc is not affiliated with or endorsed by Sony Interactive
Entertainment. PlayStation is a trademark of its owner.