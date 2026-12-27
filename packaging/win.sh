#!/bin/sh
# Build the Windows host tools (xcp-a2l, xcp-client and xcp-gui) and pack them
# into one self-extracting installer that installs into C:\e200-toolchain.
#
# `make win` sets CARGO, CLIENT_DIR and WIN_DEST and runs this script. It needs
# NSIS: `pacman -S mingw-w64-ucrt-x86_64-nsis` in MSYS2.
set -eu

root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
dest=${WIN_DEST:-$root/build/win}
client=${CLIENT_DIR:-$root/client}
pkg=xcp-tools

for tool in makensis cygpath; do
    command -v "$tool" >/dev/null 2>&1 || {
        echo "$pkg: required command not found: $tool" >&2
        exit 1
    }
done
# Git Bash running MSYS2's make loses TMP; link.exe and makensis then try to
# write to C:\WINDOWS.
TMP=${TMP:-$(cygpath -w /tmp)}
TEMP=$TMP
export TMP TEMP

# The C runtime is linked in: the toolchain's bin folder has its own, possibly
# older, vcruntime140.dll, which the tools would load.
(
    cd "$client"
    CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS='-C target-feature=+crt-static' \
        "${CARGO:-cargo}" build --release --workspace
)

version=$(tr -d '\r' < "$client/xcp-gui/Cargo.toml" | sed -n 's/^version = "\(.*\)"/\1/p' | head -n 1)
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
    "-DBIN_DIR=$(cygpath -w "$client/target/release")" \
    "-DROOT=$(cygpath -w "$root")" \
    "-DOUT=$(cygpath -w "$out")" \
    "$(cygpath -w "$root/packaging/win.nsi")"
echo "$out"
