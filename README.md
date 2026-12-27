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
| Linux | 64-bit (x86_64) with glibc 2.35, such as Ubuntu 22.04 | Needs a desktop session, fontconfig and ALSA. Updating needs `curl`. |
| macOS | macOS 11 (Apple Silicon) | |
| macOS (Intel) | macOS 10.12 | |

The window also needs a graphics card with DirectX 12, Vulkan, Metal or
OpenGL support.

## Install

Download the file for your system from the Releases page.

| System | File | Install |
|---|---|---|
| Windows | `BorrowDisc-Setup-x.y.z.exe` | Run it. |
| Ubuntu, Debian | `borrowdisc_x.y.z_amd64.deb` | `sudo apt install ./borrowdisc_x.y.z_amd64.deb` |
| Other Linux | `BorrowDisc-x.y.z-x86_64.AppImage` | Make it executable and run it. |
| macOS | `BorrowDisc-x.y.z-macos.dmg` | Open it and drag BorrowDisc to Applications. |

The programs are not signed with a paid certificate, so Windows, macOS or an
antivirus may warn about them or block them the first time.

## Update

BorrowDisc checks GitHub for a newer release when it starts, and when you
click **Check for updates**. The **Update** button downloads the new version,
replaces the program files and restarts BorrowDisc, without running an
installer. The `.deb` package asks for your password. Nothing is changed
without that click. Linux needs `curl`.

On Windows, close other BorrowDisc windows first. A file that an antivirus
or another program is holding is waited for, for up to a minute.

## Controls

The keyboard is the controller in port 1.

| Controller | Key |
|---|---|
| Directions | Arrow keys |
| Cross, Circle | X, C |
| Square, Triangle | Z, S |
| L1, R1 | Q, E |
| L2, R2 | 1, 3 |
| Start, Select | Enter, Backspace |
| Open or close the lid | L |

Memory cards are `card1.mcr` and `card2.mcr` in the `memcards` folder. They
are plain 128 KB images, as other emulators use.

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