# AGENTS.md

Pengetahuan umum untuk siapa pun (manusia atau agen AI) yang mengerjakan repo ini.

## Proyek

BorrowDisc: emulator PS1 dengan Rust, lisensi GPL-3.0. Fitur pembeda: kontrol tutup disc seperti konsol asli (buka, ganti disc, tutup) kapan saja saat berjalan.

Status: GTE, controller DualShock (keyboard dan gamepad, belum dicoba dengan stik fisik), memory card, save state, CD-ROM, dan tutup disc sudah ada. BIOS SCPH-1001 menampilkan intro, menu, dan layar memory card. SPU sudah ada dan GUI memutar suaranya. MDEC juga sudah ada. GTE lulus `gte/test-all`, tetapi banyak test ROM lain belum diuji. Game asli yang sudah dicoba: Metal Slug X (NTSC-U) sampai bermain di stage 1. Urutan kerja ada di [ROADMAP.md](ROADMAP.md).

## Struktur rencana

| Path | Isi |
|---|---|
| `crates/core` | Emulasi: CPU, bus, DMA, GPU, GTE, SPU, CD-ROM, MDEC, SIO, timer |
| `crates/cli` | Runner headless untuk test dan debugging |
| `crates/render` | Menggambar ulang dengan kartu grafis (wgpu) dari daftar perintah GPU di `core`, tanpa bergantung pada jendela |
| `crates/netplay` | Main bersama lewat jaringan (lockstep), tanpa bergantung pada UI |
| `crates/data` | Folder data pengguna: pengaturan, BIOS, save |
| `crates/bios` | BIOS pengganti, ditulis dari nol; berjalan di PS1, di luar workspace |
| `crates/gui` | Jendela, audio, input, UI (usulan: egui + wgpu) |
| `tests/` | Test integrasi dengan test ROM |

## Aturan arsitektur

- `core` tidak bergantung pada jendela, audio, jam sistem, atau thread. Semua I/O lewat trait atau buffer.
- `core` deterministik: input dan disc yang sama menghasilkan hasil yang sama.
- Waktu diukur dalam siklus CPU (33,8688 MHz) lewat satu scheduler.
- Status tutup dan disc aktif adalah bagian dari state emulator, sehingga ikut masuk save state.
- `unsafe` hanya jika perlu, disertai komentar alasan.
- Tambah dependency hanya jika lisensinya kompatibel dengan GPL-3.0.

## Perintah

```
cargo build
cargo test --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo run --release
```

BIOS pengganti (BorrowBios; versinya di `crates/bios/Cargo.toml`, naikkan bila perilakunya berubah dan sudah dirilis): `bash crates/bios/build.sh` (hasil di `target/bios/`). Aplikasi membawa `assets/borrowbios.bin` sebagai BIOS bawaan; `build.sh` memperbaruinya, jadi commit file itu bersama perubahan `crates/bios`. Jalankan `kerneltest.exe` dengan `--exe` memakai BIOS kita dan BIOS konsol; keluarannya harus sama. Untuk memory card, jalankan cardtest.exe dengan kartu di slot pertama pada kedua BIOS, lalu bandingkan keluaran dan isi kartunya. Untuk memuat program lain, jalankan exectest.exe dengan exectest.iso di drive pada kedua BIOS. Untuk memori, thread, CD-ROM asinkron, dan huruf, jalankan systest.exe dengan exectest.iso pada kedua BIOS. Huruf digambar sendiri di `crates/bios/make-font.js` (jalankan dengan node setelah mengubahnya); jangan menyalin huruf dari BIOS lain. Untuk controller dan file disc, jalankan iotest.exe dengan disc yang sama dan controller di kedua port. Tulis BIOS hanya dari dokumentasi dan perilaku yang teramati, jangan dari disassembly BIOS lain.

`cargo run` menjalankan GUI. CLI: `cargo run --release -p borrowdisc-cli`.

Emulator hampir selalu perlu `--release` agar kecepatannya layak.

## Ringkasan hardware

| Komponen | Catatan |
|---|---|
| CPU | MIPS R3000A, 33,8688 MHz, ada branch delay slot dan load delay slot |
| RAM | 2 MB utama, 1 KB scratchpad, BIOS 512 KB |
| GPU | VRAM 1 MB (1024x512, 16-bit) |
| GTE | COP2, matematika 3D fixed-point |
| SPU | 24 voice, RAM suara 512 KB |
| CD-ROM | Controller terpisah, komunikasi lewat perintah, respons, dan interrupt |

## Tutup disc (fitur utama)

Perilaku yang ditiru, **cocokkan dengan psx-spx dan test sebelum dianggap benar**:

- Byte status CD-ROM punya bit ShellOpen (bit 4).
- Bit itu tetap menyala setelah tutup ditutup, sampai game membaca status (`Getstat`).
- Membuka tutup saat membaca memutus pembacaan dan memunculkan interrupt error (INT5).
- Setelah ditutup, drive perlu waktu spin-up. Jangan dibuat instan, karena game bisa mendeteksi pergantian lewat urutan ini.

## Referensi

- [psx-spx](https://psx-spx.consoledev.net/): spesifikasi hardware. Halaman depannya menyatakan lisensi republikasinya tidak jelas, jadi tautkan saja, jangan salin isinya ke repo.
- [ps1-tests](https://github.com/JaCzekanski/ps1-tests) (MIT): test CPU, GPU, GTE, DMA, SPU, MDEC, timer, dan `cdrom/disc-swap`.
- [PCSX-Redux](https://github.com/pcsx-redux/pcsx-redux) (tertulis GPL-2.0): acuan fitur dan debugger. Jangan menyalin kode tanpa memeriksa lisensi di header file tersebut; GPL-2.0-only tidak bisa digabung dengan GPL-3.0.
- [OpenBIOS](https://github.com/pcsx-redux/nugget): BIOS pengganti gratis, bisa dipakai untuk pengembangan. Periksa lisensinya sebelum didistribusikan.

## Folder data pengguna

Semua milik pengguna ada di satu folder data, bukan di repo atau folder program. Saat pertama dibuka, GUI menanyakan lokasinya (saran: `Documents/BorrowDisc`) dan menyimpan pilihan itu di `BorrowDisc/location.txt` dalam folder konfigurasi sistem. Variabel `BORROWDISC_HOME` mengalahkan pilihan tersebut. Isinya:

```
BorrowDisc/
  settings.ini
  bios/  games/  covers/  memcards/  savestates/  screenshots/  logs/
```

File yang sudah ada tidak boleh ditimpa saat folder disiapkan. Path diurus `crates/data`, sedangkan `core` tidak mengenal folder ini.

## BIOS dan game

- Jangan pernah commit, lampirkan, atau bagikan BIOS asli, image disc, atau potongannya.
- Test di CI hanya memakai file yang boleh didistribusikan.
- Jalankan BIOS dan game dari path di luar repo.

## Konvensi

- Kode, komentar, dan pesan commit dalam bahasa Inggris.
- Satu commit untuk satu perubahan logis.
- Perbaikan akurasi disertai test yang menunjukkan perilakunya.
- Netplay mencocokkan `COMPAT` di `crates/netplay`, bukan versi aplikasi. Naikkan bila emulasi, isi save state, atau pesan jaringan berubah. Test sidik jari di `crates/netplay` menangkap sebagian besar perubahan, tidak semuanya (tanpa disc, jadi CD-ROM, GTE, dan MDEC tidak ikut).
- Field baru pada state emulator ikut diserialisasi (`crates/core/src/state.rs`); kalau tata letaknya berubah, naikkan `FORMAT`.
- Perilaku hardware yang belum pasti diberi komentar `// UNVERIFIED:` beserta sumbernya.

## Rilis

- GUI mengecek rilis terbaru lewat `curl` (`crates/gui/src/update.rs`) dan memperbarui diri sesuai cara pasangnya: Windows menimpa file program dari `BorrowDisc-Update-x.y.z.zip` (file lama diberi akhiran `.old` dan dihapus saat dibuka lagi; installer hanya untuk pemasangan pertama), AppImage, `.deb` (`pkexec apt-get`), atau `.app` macOS. Nama file rilis, nama program `borrowdisc`, lokasi `/usr/bin/borrowdisc`, isi `.app`, dan format tag `vx.y.z` jangan diubah tanpa mengubah kode itu.
- Nama package tetap `borrowdisc-gui`, tetapi programnya `borrowdisc`. CLI hanya untuk pengembangan dan tidak ikut dirilis.
- Ikon di `assets/` dibuat oleh `node assets/make-icons.js`; script paket Linux dan macOS ada di `packaging/`.
- Versi ada di `[workspace.package]` pada `Cargo.toml`, dimulai dari 0.0.1.
- Rilis dibuat manual: GitHub > Actions > **Release** > **Run workflow** (branch `main`), lalu centang sistem yang dibangun (default hanya Windows). Linux menghasilkan AppImage dan `.deb`, macOS `.dmg` universal (ditambah `.app.tar.gz` untuk update). Linux dibangun di container `ubuntu:22.04` (glibc 2.35). Syarat minimum ada di README.md; perbarui jika build berubah. Rilis tanpa Windows tidak ditandai `latest`, supaya aplikasi Windows tidak menawarkannya sebagai update.
- Hasil rilis Windows: installer `BorrowDisc-Setup-x.y.z.exe` (script `installer/borrowdisc.iss`, Inno Setup). Ada juga `BorrowDisc-Update-x.y.z.zip` yang dipakai tombol Update. File baru di paket harus ditambahkan ke ZIP, installer, dan `WINDOWS_FILES`.
- `AppId` di script installer tidak boleh diganti, dan installer tidak boleh menyentuh `Documents/BorrowDisc`.
- Workflow menolak versi yang tidak lebih tinggi dari tag `vx.y.z` yang sudah ada. Untuk rilis baru, naikkan versi, jalankan `cargo update --workspace`, commit, push, lalu klik.
