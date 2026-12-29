#!/usr/bin/env bash
# Usage: pgo-build.sh [TARGET...]
#
# Builds the release program with profile-guided optimisation: first runs
# crates/cli/examples/pgo_train.rs in an instrumented build on this machine,
# then builds borrowdisc-gui with what that recorded. With targets, builds once
# for each of them, training for each. RUSTFLAGS is kept.
set -euo pipefail

rustup component add llvm-tools-preview
mkdir -p target/pgo

# Rust on Windows needs C:/ paths, which Git Bash calls `pwd -W`.
root="$(pwd -W 2>/dev/null || pwd)"
host="$(rustc -vV | sed -n 's/^host: //p')"
profdata="$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-profdata"
flags="${RUSTFLAGS:-}"

# Both builds must choose the same packages and target. With another choice
# Cargo may name the functions of the emulator differently, and then none of
# the record is used, without any error.
build=(cargo build --release --locked
    -p borrowdisc-gui -p borrowdisc-cli --bin borrowdisc --example pgo_train)

# Trains and builds for one target, or for this machine when given none.
optimise() {
    local target=() built="release"
    if [[ $# -gt 0 ]]; then
        target=(--target "$1")
        built="$1/release"
    fi
    local raw="$root/target/pgo/raw-${1:-host}"
    local profile="$root/target/pgo/${1:-host}.profdata"
    local log="$root/target/pgo/build.log"

    CARGO_TARGET_DIR="$root/target/pgo/train" RUSTFLAGS="$flags -Cprofile-generate=$raw" \
        "${build[@]}" ${target[@]+"${target[@]}"}
    # Build scripts and macros may be instrumented too; only training counts.
    rm -rf "$raw"
    # An Intel program only runs on Apple Silicon with Rosetta.
    if ! "$root/target/pgo/train/$built/examples/pgo_train"; then
        [[ $# -gt 0 && "$1" != "$host" ]] || exit 1
        echo "::warning::Cannot train for $1, building it without."
        "${build[@]}" "${target[@]}"
        return
    fi
    "$profdata" merge -o "$profile" "$raw"

    # Say so if the record does not fit the emulator, instead of building
    # without it unnoticed.
    if ! RUSTFLAGS="$flags -Cprofile-use=$profile -Cllvm-args=-pgo-warn-missing-function" \
        "${build[@]}" ${target[@]+"${target[@]}"} > "$log" 2>&1; then
        grep -v "no profile data available" "$log"
        exit 1
    fi
    if grep -q "no profile data available.*borrowdisc_core3cpuNt[A-Za-z0-9_]*3Cpu4step" "$log"; then
        echo "The training record was not used." >&2
        exit 1
    fi
    grep -v "no profile data available" "$log" | tail -n 3
}

if [[ $# -eq 0 ]]; then
    optimise
else
    for target in "$@"; do
        optimise "$target"
    done
fi
