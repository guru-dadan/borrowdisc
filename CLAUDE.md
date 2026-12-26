# CLAUDE.md

@AGENTS.md

Bagian di bawah khusus untuk Claude.

## Komunikasi

- Balas pengguna dalam bahasa Indonesia. Kode dan commit tetap bahasa Inggris.

## Lingkungan (dicek 2026-12-26)

- Windows 11, PowerShell sebagai shell utama, Git Bash tersedia.
- Rust stable 1.100.1, host `x86_64-pc-windows-msvc`, Visual Studio Build Tools 2026. Kompilasi program kecil berhasil.
- `cmake`, `ninja`, `gcc`, `clang` tidak ada di PATH, dan Python tidak terpasang. Utamakan crate Rust murni; beri tahu pengguna sebelum menambah dependency yang butuh toolchain C/C++.

## Cara kerja

- Kerjakan sesuai fase di `ROADMAP.md`, dan centang item yang sudah benar-benar selesai.
- Sebelum menulis perilaku hardware, baca bagian terkait di psx-spx. Jangan mengandalkan ingatan untuk nomor register, bit, atau timing.
- Sebelum menyatakan selesai: `cargo fmt`, `cargo clippy`, dan `cargo test` harus lulus. Kalau ada yang tidak dijalankan, katakan.
- Untuk bug emulasi, cari dulu test ROM yang mereproduksinya sebelum mengubah kode.
- Jangan menambah recompiler atau renderer hardware sebelum fasenya, kecuali diminta.
- Commit atau push hanya jika diminta.
