#!/bin/sh
set -eu
export LC_ALL=C

fail() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}

check_elf() {
    elf=$1
    headers=$(readelf -W -l "$elf") || fail "could not read ELF headers: $elf"
    dynamic=$(readelf -W -d "$elf") || fail "could not read ELF dynamic section: $elf"
    versions=$(readelf -W -V "$elf") || fail "could not read ELF symbol versions: $elf"
    incompatible=0

    if ! printf '%s\n' "$headers" | grep -Fq 'interpreter: /lib64/ld-linux-x86-64.so.2]'; then
        printf 'error: expected the system x86_64 ELF interpreter\n' >&2
        incompatible=1
    fi
    if printf '%s\n' "$dynamic" | grep -Eq '\((RPATH|RUNPATH)\)|/nix/store/'; then
        printf 'error: release ELF must not have RPATH, RUNPATH, or Nix dependencies\n' >&2
        incompatible=1
    fi
    unsupported=$(printf '%s\n' "$versions" | sed -n 's/.*Name: GLIBC_\([^ ]*\).*/\1/p' | awk '
        !/^[0-9]+\.[0-9]+(\.[0-9]+)?$/ { print "GLIBC_" $0; next }
        {
            split($0, version, ".")
            if (version[1] != 2 || version[2] > 31 || (version[2] == 31 && version[3] > 0))
                print "GLIBC_" $0
        }
    ' | sort -u)
    if [ -n "$unsupported" ]; then
        printf 'error: symbol versions outside the Ubuntu 20.04 glibc 2.31 baseline:\n%s\n' "$unsupported" >&2
        incompatible=1
    fi
    [ "$incompatible" -eq 0 ] || return 1
    printf 'ELF baseline check passed: %s\n' "$elf"
}

if [ "${1:-}" = --check ]; then
    [ "$#" -eq 2 ] || fail "usage: $0 --check ELF"
    check_elf "$2"
    exit 0
fi
[ "$#" -eq 0 ] || fail "usage: $0 [--check ELF]"

[ -r /etc/os-release ] || fail 'Ubuntu 20.04 LTS x86_64 is required'
. /etc/os-release
[ "${ID:-}:${VERSION_ID:-}:$(uname -m)" = ubuntu:20.04:x86_64 ] || fail 'build on Ubuntu 20.04 LTS x86_64'
[ "$(getconf GNU_LIBC_VERSION)" = 'glibc 2.31' ] || fail 'the build environment must use glibc 2.31'
[ -z "${IN_NIX_SHELL:-}${NIX_CC:-}" ] || fail 'build outside the Nix shell'

cd "$(dirname "$0")/.."
output_dir=target/ubuntu-20.04
target_triple=x86_64-unknown-linux-gnu
toolchain=$(sed -n 's/^channel = "\([^"]*\)"$/\1/p' rust-toolchain.toml)
compiler=$(rustup which --toolchain "$toolchain" rustc)
unset LD_LIBRARY_PATH LD_PRELOAD LIBRARY_PATH PKG_CONFIG_PATH PKG_CONFIG_LIBDIR PKG_CONFIG_SYSROOT_DIR
CC=/usr/bin/cc PKG_CONFIG=/usr/bin/pkg-config CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=/usr/bin/cc RUSTC="$compiler" \
    rustup run "$toolchain" \
    cargo build --locked --release --target "$target_triple" --target-dir "$output_dir" \
    -p linkd-desktop --bin linkdisplay

elf="$output_dir/$target_triple/release/linkdisplay"
check_elf "$elf"
libraries=$(ldd -r "$elf" 2>&1) || fail "$libraries"
if printf '%s\n' "$libraries" | grep -Eq 'not found|undefined symbol|/nix/store/'; then
    fail "$libraries"
fi
printf 'Release candidate: %s\n' "$elf"
