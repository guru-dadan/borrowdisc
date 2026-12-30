#!/usr/bin/env bash
# Builds the BIOS (bios.bin) and the programs that test its kernel calls
# (kerneltest.exe, cardtest.exe and the others) into target/bios. Needs the stable Rust toolchain with the
# rust-src component; RUSTC_BOOTSTRAP lets it build `core` for the PS1.
set -euo pipefail
cd "$(dirname "$0")"
RUSTC_BOOTSTRAP=1 cargo build --release --locked "$@"
out=../../target/bios
cp "$out/mipsel-sony-psx/release/bios.exe" "$out/bios.bin"
cp "$out/mipsel-sony-psx/release/kerneltest.exe" "$out/kerneltest.exe"
for program in cardtest exectest iotest systest child; do
    cp "$out/mipsel-sony-psx/release/$program.exe" "$out/$program.exe"
done
# A disc with the program exectest loads, if node is there to make it.
if command -v node >/dev/null; then
    node make-test-disc.js "$out/child.exe" "$out/exectest.iso"
fi
# The image the app carries as its built-in BIOS; commit it with the change that
# made it.
cp "$out/bios.bin" ../../assets/borrowbios.bin
echo "built $out/bios.bin, $out/kerneltest.exe and $out/cardtest.exe"
