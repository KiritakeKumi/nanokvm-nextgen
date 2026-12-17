#!/usr/bin/env bash
set -euo pipefail
base=$PWD
w=$base/work
# "make libopenssl" precedes Buildroot's top-level staging symlink.
sysroot=$w/buildroot/output/host/riscv64-buildroot-linux-gnu/sysroot
runtime=$w/buildroot/output/target
test -f "$sysroot/usr/include/openssl/ssl.h"
test -e "$runtime/lib/ld-linux-riscv64-lp64d.so.1"
bin=$w/root/usr/bin
target=riscv64gc-unknown-linux-gnu
export CARGO_TARGET_RISCV64GC_UNKNOWN_LINUX_GNU_LINKER=riscv64-linux-gnu-gcc
export CC_riscv64gc_unknown_linux_gnu=riscv64-linux-gnu-gcc
export AR_riscv64gc_unknown_linux_gnu=riscv64-linux-gnu-ar
export RISCV64GC_UNKNOWN_LINUX_GNU_OPENSSL_DIR="$sysroot/usr"
export RISCV64GC_UNKNOWN_LINUX_GNU_OPENSSL_LIB_DIR="$sysroot/usr/lib"
export CARGO_NET_GIT_FETCH_WITH_CLI=true
export CARGO_PROFILE_RELEASE_STRIP=symbols
export CARGO_PROFILE_RELEASE_OPT_LEVEL=2
riscv64-linux-gnu-gcc -Wall -Wextra -Werror -O3 backend/capture.c -o "$bin/nanokvm-capture"
qemu-riscv64 -L "$runtime" "$bin/nanokvm-capture" --test
cd "$w/controller"
python3 "$base/backend/patch.py"
cargo build --locked --release --target "$target" --no-default-features -p leafkvm-server
install -m755 "target/$target/release/leafkvm-server" "$bin/"
qemu-riscv64 -L "$runtime" "$bin/leafkvm-server" --help
