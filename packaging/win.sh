#!/bin/sh
# Collect the Windows programs, each of which runs on its own, in build/win/bin
# and pack them into one self-extracting installer for C:\e200-toolchain.
#
# `make win` builds the programs, sets GUI_BUNDLE, CLIENT_DIR and WIN_DEST and
# runs this script. It needs, from MSYS2, NSIS, CMake and a C compiler:
# `pacman -S mingw-w64-ucrt-x86_64-{nsis,cmake,ninja,gcc}`.
# PKG_VERSION (X.Y.Z) is the installer's version, by default that of the crates;
# a release sets it from its tag.
set -eu

root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
dest=${WIN_DEST:-$root/build/win}
client=${CLIENT_DIR:-$root/client}
bundle=${GUI_BUNDLE:-$client/target/bundle}
pkg=xcp-tools

for tool in makensis cygpath objdump; do
    command -v "$tool" >/dev/null 2>&1 || {
        echo "$pkg: required command not found: $tool" >&2
        exit 1
    }
done
# Git Bash running MSYS2's make loses TMP; makensis then tries to write to
# C:\WINDOWS.
TMP=${TMP:-$(cygpath -w /tmp)}
TEMP=$TMP
export TMP TEMP

# The programs, as they are in the GUI too.
bin=$dest/bin
mkdir -p "$bin"
cp "$bundle"/*.exe "$client/target/release/xcp-gui.exe" "$bin/"
for exe in "$bin"/*.exe; do
    # Only DLLs of Windows itself: the toolchain's bin folder has a possibly
    # older vcruntime140.dll, and another computer may have none.
    if objdump -p "$exe" | grep -iE 'DLL Name: (vcruntime|msvcp|lib|cyg|msys)'; then
        echo "$pkg: $exe does not run on its own" >&2
        exit 1
    fi
done

# The demo servers' A2L files, and their client sessions.
demos=$dest/demos
mkdir -p "$demos"
for pair in server-c:xcp_demo_c server-rust:xcp-demo-rust; do
    name=${pair%%:*}
    program=${pair#*:}
    cp "$bundle/$program.a2l" "$demos/"
    sed "s|^a2l *= *\"demo.a2l\"|a2l       = \"../a2l/$program.a2l\"|" \
        "$root/$name/client.toml" > "$demos/$name.toml"
    grep -F "\"../a2l/$program.a2l\"" "$demos/$name.toml" >/dev/null || {
        echo "$pkg: could not point $name/client.toml at $program.a2l" >&2
        exit 1
    }
done

version=$(tr -d '\r' < "$client/xcp-gui/Cargo.toml" | sed -n 's/^version = "\(.*\)"/\1/p' | head -n 1)
version=${PKG_VERSION:-$version}
# Named like the .deb: xcp-tools-<tag>_<date><time>[+dirty]-setup.exe
tag=$(git -C "$root" describe --tags --abbrev=0 2>/dev/null || echo "v$version")
stamp=$(date +%Y%m%d%H%M%S)
dirty=
if [ -n "$(git -C "$root" status --porcelain 2>/dev/null)" ]; then
    dirty=+dirty
fi
mkdir -p "$dest"
out=$dest/${pkg}-${tag}_${stamp}${dirty}-setup.exe

makensis -V2 -WX \
    "-DVERSION=$version" \
    "-DBIN_DIR=$(cygpath -w "$bin")" \
    "-DDEMO_DIR=$(cygpath -w "$demos")" \
    "-DROOT=$(cygpath -w "$root")" \
    "-DOUT=$(cygpath -w "$out")" \
    "$(cygpath -w "$root/packaging/win.nsi")"
echo "$out"
