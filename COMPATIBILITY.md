# Game compatibility with the built-in kernel

Tested on 2026-12-30 with built-in kernel 0.1.1 (including threads, malloc, asynchronous CD-ROM and the built-in font), without a window (button presses played from a script). Sound and how the games feel to play were not tested.

| Game | Without a memory card | With a memory card |
|---|---|---|
| Crash Bandicoot: Warped (USA) | Runs up to the warp room | Saving and loading work |
| Metal Slug X (USA) | Runs up to the menu and demo | Passes the card check, up to character select; saving not tried |
| Metal Slug X (Japan) | Runs up to the menu and demo | Passes the card check, up to the menu; saving not tried |

Kernel 0.1.0 (BorrowDisc 0.3.4) failed with a memory card in all three games: Crash could not save or load, and Metal Slug X stopped at "Checking memory card".

A GameShark disc (CDX 3) was swapped for Metal Slug X (Japan): the cheats worked up to playing stage 1.

Not tested: `.ecm` files. The built-in kernel has no Japanese font yet (the characters show as boxes); Metal Slug X (Japan) uses its own font.
