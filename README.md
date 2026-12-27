# BorrowDisc

A PS1 emulator with full lid control, written in Rust.

> **Status: planning.** There is no release yet.

## Goal

Open the lid, swap the disc, and close it again, just like on the
real console. This makes it possible to use discs that need a swap,
such as cheat discs.

## Install and update (Windows)

From the Releases page, run `BorrowDisc-Setup-x.y.z.exe`. To update, run
the newer installer, or close BorrowDisc and extract
`BorrowDisc-Update-x.y.z.zip` into `%LOCALAPPDATA%\Programs\BorrowDisc`.

BorrowDisc checks GitHub for a newer release when it starts, and when you
click **Check for updates**. On Windows the **Update** button downloads the
installer and starts it; nothing is installed without that click.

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