# Roadmap BorrowDisc

Emulator PS1 dengan kontrol tutup disc penuh, ditulis dengan Rust.

Setiap fase selesai kalau **kriteria selesai**-nya terpenuhi, bukan berdasarkan tanggal.

## Prinsip urutan

1. Akurasi dulu, kecepatan belakangan. Interpreter sebelum recompiler.
2. Core bisa dites tanpa jendela (headless) sejak awal.
3. Fitur khas (buka tutup, ganti disc) dirancang sejak fase CD-ROM, bukan ditempel di akhir.

## Fase 0: Fondasi

- [x] Cargo workspace: `crates/core`, `crates/cli`
- [x] `.gitignore`: tambah `target/`, file BIOS, dan image disc
- [x] CI GitHub Actions: `fmt`, `clippy`, `test`
- [x] Isi `.github/dependabot.yml` (`cargo` dan `github-actions`)
- [x] Ganti `SECURITY.md` yang masih berisi template

**Selesai kalau:** `cargo test` lulus di CI.

## Fase 1: CPU dan memori

- [x] Peta memori dan bus (RAM, scratchpad, BIOS ROM, register I/O)
- [x] Interpreter MIPS R3000A, termasuk branch delay slot dan load delay slot
- [x] COP0: exception dan interrupt
- [x] Loader PS-EXE
- [x] Output TTY BIOS ke terminal (sudah dicek dengan BIOS SCPH-1001)

**Selesai kalau:** BIOS berjalan sampai mencetak teks ke TTY, dan test CPU lulus.

## Folder data pengguna

- [x] `Documents/BorrowDisc` dengan subfolder dan `settings.ini`
- [x] CLI memakai BIOS dari folder `bios/`
- [x] Memory card, save state, screenshot, dan log ditulis ke subfoldernya

## Fase 2: DMA, timer, interrupt, GPU dasar

- [x] Interrupt controller, DMA, timer (transfer DMA masih instan; sinkronisasi HBlank timer 0 belum)
- [x] GPU software renderer: perintah GP0/GP1, VRAM 1 MB, segitiga, kotak, garis, tekstur, CLUT
- [x] Frontend `crates/gui`: tampilan video dan VBlank

**Selesai kalau:** logo boot BIOS tampil benar, test GPU dasar cocok dengan gambar referensi.

Status: logo boot SCPH-1001 sudah tampil. Perbandingan dengan gambar referensi ps1-tests belum dilakukan.

## Fase 3: GTE dan input

- [x] GTE (COP2) lengkap beserta flag (`gte/test-all` lulus 1150/1150)
- [x] Controller digital lewat SIO dengan keyboard
- [x] Gamepad lewat `gilrs` (di Linux perlu `libudev`; belum dicoba dengan stik fisik)
- [x] Memory card (file di disk)

**Selesai kalau:** `gte/test-all` lulus, dan demo 3D bisa dikendalikan.

Status: dengan BIOS SCPH-1001, intro 3D dan menu tampil, tombol Cross membuka layar memory card, dan save buatan di kartu terbaca. Menulis ke kartu baru diuji dengan unit test.

## Fase 4: CD-ROM dan tutup disc (fitur utama)

- [x] Parser BIN/CUE, multi-track (juga `.iso`)
- [x] Controller CD-ROM: perintah, FIFO respons, interrupt, timing seek dan baca (timing seek dan spin-up masih perkiraan; audio dibahas di Fase 5)
- [x] State machine drive: `Tertutup+ada disc`, `Terbuka`, `Tertutup+kosong`, `Spin-up`
- [x] Aksi pengguna: **buka tutup**, **pilih disc**, **tutup**
- [x] Bit status ShellOpen dan respons error saat tutup terbuka, termasuk saat sedang membaca
- [x] Tombol dan hotkey (L) di GUI, indikator status tutup

**Selesai kalau:** test `cdrom/disc-swap` lulus, dan game multi-disc bisa diganti discnya di tengah permainan.

Status: byte status `cdrom/disc-swap` sama dengan log konsol asli (baris terakhirnya berbeda kalimat), dan tukar disc dari disc cheat CDX 3 ke Metal Slug X bisa dimainkan. Belum dicoba dengan game multi-disc.

## Fase 5: Audio dan video

- [ ] SPU: 24 voice, ADPCM, ADSR, reverb (sudah ditulis di `core` dan diputar di GUI; belum dibandingkan dengan konsol asli)
- [ ] CD-DA dan XA audio (sudah ditulis; CD-DA jalan di CD Player BIOS; XA dan maju/mundur cepat baru diuji dengan unit test)
- [x] MDEC (FMV) (test `mdec` dari ps1-tests menghasilkan gambar yang benar; beberapa piksel masih beda satu tingkat dari konsol asli, dan decoding masih instan)
- [ ] Sinkronisasi audio dan video (frame diatur mengikuti suara, kecepatan putar dikoreksi paling banyak 0,5%, clock video NTSC sudah benar; belum dinilai dengan telinga saat bermain)

**Selesai kalau:** game komersial (salinan milik sendiri) bisa dimainkan dari awal dengan suara dan FMV.

Status: intro BIOS SCPH-1001 menghasilkan suara (direkam lewat CLI `--audio`). `spu/memory-transfer` lulus semua (lama transfer DMA suara masih perkiraan, dan DMA kanal lain masih instan). Di menu BIOS satu frame butuh sekitar 16 ms di PC pengembang, sehingga suara bisa tersendat di layar seberat itu (urusan Fase 8). Metal Slug X tidak memakai XA maupun CD-DA pada bagian yang dicoba. Crash Bandicoot: Warped (NTSC-U) berjalan tanpa jendela dari logo, demo, dan cutscene pembuka sampai warp room dengan gambar benar; satu frame butuh sekitar 10 ms di core cepat PC pengembang dan 18 ms di core hemat daya (batasnya 16,7 ms), sehingga PC yang lebih lemah masih akan tersendat (urusan Fase 8). XA terdecode dari sektor disc itu, tetapi belum terdengar diputar oleh gamenya.

## Fase 6: Kenyamanan pemain

- [x] Save state (termasuk status tutup dan disc aktif; satu slot per disc)
- [x] Analog dan DualShock dengan getar (protokol diuji dengan unit test; belum dicoba dengan game dan stik fisik)
- [x] Pengelola memory card di jendela sendiri: salin, pindah, hapus, impor `.mcs`/`.psv`, buka `.gme`/`.vmp` (`.psv` dan `.vmp` belum dicoba dengan file asli)
- [x] Format disc tambahan (CHD, ISO, M3U untuk multi-disc; CHD baru diuji dengan file kecil buatan test, belum dengan hasil `chdman`)
- [x] Pengaturan, daftar game, fullscreen
- [x] Rilis pertama untuk Windows

**Selesai kalau:** ada rilis yang bisa dipakai tanpa menyentuh terminal.

## Fase 7: Alat debugging

Debugger sederhana (disassembler, step, breakpoint) sebaiknya sudah dibuat sejak Fase 1 di CLI. Fase ini membawanya ke GUI.

- [x] Debugger CPU: breakpoint exec/read/write, register, call stack (tab Debugger di penampil; akses lewat DMA tidak tertangkap, call stack dihitung sejak debugger berjalan)
- [x] Penampil memori, VRAM, dan register hardware (jendela sendiri, dari Settings; register yang ditampilkan: CPU, COP0, IRQ, DMA, timer, GPU, CD-ROM, dan sebagian SPU)
- [x] Log perintah GPU dan CD-ROM (tab Commands di penampil; 4000 baris terakhir, hanya dicatat selama tab itu dibuka)
- [x] GDB server (port 3333, hanya dari komputer ini, mati secara bawaan; diuji dengan klien tiruan, belum dengan GDB asli)

## Fase 8: Performa dan lanjutan

- [x] Profiling, lalu recompiler (dynarec) x86-64 hanya jika memang dibutuhkan (profiling awal dengan Crash Warped, kira-kira: CPU 39%, timing video 15%, menggambar 15%, loop luar 12%, timer 9%, sisanya 10%; tiga perampingan kecil tidak mempercepat. PGO: Crash Warped dari 7,0 menjadi 4,5 ms per frame di core cepat dan dari 17,5 menjadi 9,6 ms di core hemat daya, hasil emulasi sama; sudah dipasang di workflow rilis dengan program latihan sendiri, rilis 0.3.0 untuk Windows dan Linux berhasil dibangun dengannya, macOS belum dicoba; recompiler tidak diperlukan sekarang)
- [x] Upscaling 2x di renderer software (bentuk 3D digambar dua kali lebih halus, dipilih di Settings; tekstur dan 2D tetap seperti aslinya)
- [ ] Renderer hardware
- [x] Rewind (tahan F7; sampai satu menit, mati secara bawaan, mulai dari awal kalau disc diganti; belum dicoba sambil bermain)
- [x] Build Linux dan macOS (dirilis lewat GitHub Actions)

## Fase 9: Netplay LAN

Tiap PC menjalankan emulatornya sendiri; yang dikirim hanya input. Tidak perlu menunggu Fase 8 selesai. Lewat internet boleh dicoba, dengan latensi sebagai risiko pengguna.

- [ ] Sambungkan dua PC di LAN (tuan rumah dan tamu) (sudah dibuat; baru diuji dengan dua aplikasi di satu PC, belum dua PC)
- [x] Cek kesamaan versi, BIOS, dan disc sebelum mulai
- [x] Jalankan serempak: input pemain 1 dan 2 dengan jeda input yang bisa diatur
- [x] Samakan memory card dari tuan rumah, tanpa menimpa kartu milik tamu
- [x] Tamu yang tidak punya disc menerimanya dari tuan rumah, hanya disimpan di memori
- [x] Buka tutup dan ganti disc ikut tersinkron (dikendalikan tuan rumah)
- [x] Deteksi kalau kedua emulator mulai berbeda (desync)

Nanti, setelah netplay dua pemain lancar di dua PC (bukan syarat selesainya fase ini):

- [ ] Multitap: sampai 8 controller untuk game yang mendukungnya, juga untuk main bareng di satu PC
- [ ] Netplay lebih dari satu tamu: tuan rumah mengumpulkan input semua pemain lalu membagikannya

**Selesai kalau:** dua PC di LAN bisa memainkan satu game berdua sampai tamat satu stage tanpa desync.

## Fase 10: BIOS bawaan

BIOS buatan sendiri yang ikut di aplikasi, sehingga pengguna tidak perlu mencari BIOS. BIOS asli tetap bisa dipilih. Ditulis dari nol berdasarkan dokumentasi: kode, logo, dan huruf dari BIOS Sony tidak boleh disalin. Alat kompilasinya diputuskan sebelum mulai.

Sudah diputuskan: Rust stable biasa, dengan `core` dibangun ulang untuk PS1 (`crates/bios/build.sh`, komponen `rust-src`). Caranya: program uji memanggil fungsi kernel, lalu keluarannya dengan BIOS kita dibandingkan dengan BIOS konsol.

Kemajuan: BIOS sudah boot sampai layar polos dan bisa menjalankan PS-EXE lewat emulator. Fungsi teks, memori, angka, dan acak, serta exception, interrupt, event, critical section, timer, dan setjmp sudah ada, dan keluaran program ujinya sama dengan SCPH-1001 (dibandingkan di emulator kita, belum di konsol). BIOS juga sudah membaca SYSTEM.CNF dan menjalankan program dari disc: Metal Slug X sampai bermain di stage 1 dan Crash Warped sampai cutscene (di runner tanpa jendela, dengan tombol otomatis). Belum ada: thread (OpenTh, ChangeTh), fungsi controller, fungsi file disc, malloc, dan huruf. Memory card sudah ada: buka, baca, tulis, hapus, ganti nama, format, dan daftar file. Isi kartu hasil cardtest.exe sama byte demi byte dengan hasil SCPH-1001 (di emulator kita); yang berbeda, SCPH-1001 tidak terlihat mengirim event setelah baca atau tulis satu sektor mentah, sedangkan BIOS kita mengirimnya sesuai psx-spx. Layar Load Game Crash Warped membaca kartu; menyimpan dari dalam game belum dicoba. Belum ada: pengganti sektor rusak dan undelete. BIOS ini sudah menjadi BIOS bawaan aplikasi (dipakai bila tidak ada file BIOS, atau dipilih di Settings) dan menunggu sampai ada disc. LoadTest, Load, Exec, LoadExec, dan FlushCache sudah ada; keluaran exectest.exe sama dengan SCPH-1001 (di emulator kita). Fungsi controller dan file disc juga sudah ada (iotest.exe). Tambalan controller dari game dan daftar perangkat sudah ditangani; GameShark CDX 1 sampai 7 dan Action Replay 4.20/4.21 pada disc yang dicoba sampai ke menunya, dan cheat CDX 3 bekerja di Metal Slug X (Japan) setelah ganti disc (di emulator kita). Disc cheat itu memanggil alamat tetap di ROM; di alamat itu ada fungsi buatan kita (`fixed.rs`). Variabel kernel harus tetap di 1000h-75E0h: di atasnya dipakai disc cheat dan sebagian game.

- [x] Boot: inisialisasi hardware dan memuat executable dari disc
- [ ] Fungsi kernel dasar: exception, interrupt, event, thread, controller
- [ ] Fungsi CD-ROM dan memory card
- [ ] Huruf sendiri untuk game yang memakai font BIOS
- [ ] Uji dengan test ROM, lalu game satu per satu (catat daftar kompatibilitas)
- [ ] Coba tukar disc dengan disc cheat, yang bergantung pada bagian dalam BIOS

**Selesai kalau:** game yang diuji bisa dimainkan tanpa BIOS asli.

## Di luar cakupan untuk sekarang

Link cable, PocketStation, dan hardware arcade.
