# Kompatibilitas game dengan kernel bawaan

Diuji 2026-12-30, kernel bawaan 0.1.1 (termasuk thread, malloc, CD-ROM asinkron, dan huruf bawaan), tanpa jendela (tombol diputar dari skrip). Suara dan rasa bermain tidak diuji.

| Game | Tanpa memory card | Dengan memory card |
|---|---|---|
| Crash Bandicoot: Warped (USA) | Jalan sampai warp room | Menyimpan dan memuat berhasil |
| Metal Slug X (USA) | Jalan sampai menu dan demo | Lolos pemeriksaan kartu, sampai pemilihan karakter; menyimpan belum dicoba |
| Metal Slug X (Japan) | Jalan sampai menu dan demo | Lolos pemeriksaan kartu, sampai menu; menyimpan belum dicoba |

Kernel 0.1.0 (BorrowDisc 0.3.4) gagal dengan memory card pada ketiga game ini: Crash tidak bisa menyimpan dan memuat, Metal Slug X macet di "Checking memory card".

Disc GameShark (CDX 3) ditukar dengan Metal Slug X (Japan): cheat bekerja sampai bermain di stage 1.

Belum diuji: file `.ecm`. Huruf Jepang dari kernel bawaan belum ada (tampil sebagai kotak); Metal Slug X (Japan) memakai hurufnya sendiri.
