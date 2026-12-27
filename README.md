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
click **Check for updates**. The **Update** button downloads the new version
and installs it: on Windows with the installer, for the `.deb` package after
asking for your password, and for the AppImage and macOS by replacing the
program. Nothing is installed without that click. Linux needs `curl`.

On Windows you can also close BorrowDisc and extract
`BorrowDisc-Update-x.y.z.zip` into `%LOCALAPPDATA%\Programs\BorrowDisc`.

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