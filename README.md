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
click **Check for updates** in **Settings**. The **Update** button downloads the new version,
replaces the program files and restarts BorrowDisc, without running an
installer. The `.deb` package asks for your password. Nothing is changed
without that click. Linux needs `curl`.

On Windows, close other BorrowDisc windows first. A file that an antivirus
or another program is holding is waited for, for up to a minute.

## Netplay

A host and up to seven guests on one local network can play together. All need
versions of BorrowDisc that can play together (the newest ones do; the app says
so if two cannot). A host on the built-in BIOS sends it to guests that need it;
with any other BIOS, all need the same one. On one, open **Settings**,
**Netplay** and click **Host a game**; on the others, type the address shown
there and click **Join**. Guests may also join while the game runs. Everyone
plays with their own controller 1 and the host's memory cards; a guest's own
cards are not changed. A guest without the host's disc is sent it, which can
take a while; it is kept in memory only and is gone when they stop. Windows may
ask whether to allow the host on your network. While playing, the host opens
and closes the lid and changes the disc for all; a guest without that disc is
sent it while the others play on, and then joins in again. Loading a state is
locked.

The host's list of players says who holds which controller and who only
watches, and can be changed at any time, the host's own place included. The
first guest is player 2; for more than two players, turn on a multitap under
**Controls**, and use a game that supports one. For two players leave the
multitap off. The host never waits for a guest: one whose network stalls has
its buttons arrive late, and one that falls more than a second behind is given
the game anew.

That copy is still a copy: keeping it in memory does not make sharing a game
legal. Play over netplay only with games you have the right to share, and
check the law where you live. BorrowDisc comes with no games.

## Settings

**Play**, **Games** and **Settings** at the top switch between the pages; the
game waits while you are away from Play. **Games** lists every disc in the games
folder, with a search, and **Insert** puts one in the deck. **Video** sets the shape and smoothing of the
picture, what draws it (the processor, up to twice as fine as the console, or the graphics card, up to eight times) and whether to start in full screen, **Audio** the volume, **System**
the BIOS, the memory cards and the save state slot, and **Folders and update**
the data folder and new versions. The choices are kept in `settings.ini`.

**Memory cards**, also at the top, opens a window with two cards side by side,
to copy, move, delete, import and export saves. The console does not have to
be on.

**System** can also open the **cheat scanner**, a window that lists the codes of
a GameShark disc while the console runs it: open the disc's list of games, pick
a game, then copy it or save it to the `cheats` folder. If a game on your disc
is another release than the codes were made for, a shift in hexadecimal moves
every address. It has been tried with a disc running CDX 3; others may store
their list differently.

## Discs

Put disc images in the `games` folder: `.cue` with its `.bin` files, `.chd`,
`.iso`, or a `.bin` alone (read as a single data track, so without CD music).

For a game on several discs, add a text file such as `My Game.m3u` with one
file name per line, in disc order. The shelf then shows one case, and **Disc
1**, **Disc 2** under the console take the other discs out of it. Change discs
as on the console: pick the disc, then close the lid.

## Covers

**Settings**, **Folders and update**, **Download covers** fetches box art for
the games in your folder from the
[libretro thumbnails](https://github.com/libretro-thumbnails/Sony_-_PlayStation)
collection, and the shelf and the **Games** page show it. Nothing is fetched
without that click. You can also put your own PNG files in the `covers` folder,
named as the game. The pictures belong to their publishers and are not part of
BorrowDisc.

## Controls

The console has two controller ports, each with a DualShock. The first
gamepad found is controller 1, the second one controller 2. The keyboard
starts as controller 1; the table shows its defaults. **Multitap** under
**Settings**, **Controls** puts one in a port, for up to eight controllers in
games that support it.

| Controller | Key | Gamepad |
|---|---|---|
| Directions | Arrow keys | D-pad |
| Cross, Circle | X, C | Bottom, right button |
| Square, Triangle | Z, S | Left, top button |
| L1, R1 | Q, E | Shoulder buttons |
| L2, R2 | 1, 3 | Triggers |
| L3, R3 | | Press the sticks |
| Start, Select | Enter, Backspace | Start, Select |
| Analog mode | A | Guide button, if the system passes it on |
| Open or close the lid | L | |
| Save state, load state | F5, F8 | |
| Rewind, when switched on in **Settings** | Hold F7 | |
| Theater mode: a large screen under the menu | T (Esc leaves) | |
| Full screen | F11 (Esc leaves) | |
| Screenshot, saved in `screenshots` | F12 | |

**Settings** at the top has **Controls**, with a drawing of each controller:
click a button on it to give it another key or gamepad button, or set all
gamepad buttons one after another. Buttons held down light up. The choice is kept
in `controls.ini` in the data folder. L, T, F5, F7, F8, F11, F12 and Esc are taken by
the window. A green dot or name is a button you set, grey is a default, red
has nothing.

The sticks and L3, R3 work in analog mode. Many games switch it on by
themselves; otherwise press A or the **Analog** button under the screen. Rumble
needs a gamepad whose motors your system supports.

A save state keeps the whole console at one moment. There are four slots per
disc, chosen in **Settings**, kept in the `savestates` folder; saving again
replaces the slot. An update of
BorrowDisc may make older states unreadable, so also save in the game.

**Rewind** goes back up to a minute while you hold F7 or the button under the
screen. It is off until you switch it on in **Settings**, uses up to 128 MB of
memory, and starts over when the disc changes. It does not undo saves on a
memory card.

Memory cards are `card1.mcr` and `card2.mcr` in the `memcards` folder. They
are plain 128 KB images, as other emulators use.

## Games and BIOS

BorrowDisc does not include or share any games. Use discs and files you own.

On first start BorrowDisc asks where to keep your settings and saves. The
suggestion is `BorrowDisc` in your documents folder.

You do not need a BIOS file: BorrowDisc brings its own, BorrowBios, written
from scratch.
It is new and has been tried with few games. If a game does not work with it,
copy a BIOS dump from your own console into the `bios` folder; it is then used
instead. **Settings**, **System** chooses between them. BorrowDisc does not
include or share any console BIOS.

## License

GPL-3.0

BorrowDisc is not affiliated with or endorsed by Sony Interactive
Entertainment. PlayStation is a trademark of its owner.