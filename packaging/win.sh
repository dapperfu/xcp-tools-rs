#!/bin/sh
# Build the Windows host tools (xcp-a2l, xcp-client and xcp-gui) and the two
# demo servers, and pack them into one self-extracting installer that installs into C:\e200-toolchain.
#
# `make win` sets CARGO, CMAKE, CLIENT_DIR and WIN_DEST and runs this script. It
# needs, from MSYS2, NSIS, CMake and a C compiler:
# `pacman -S mingw-w64-ucrt-x86_64-{nsis,cmake,ninja,gcc}`.
set -eu

root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
dest=${WIN_DEST:-$root/build/win}
client=${CLIENT_DIR:-$root/client}
pkg=xcp-tools

cmake=${CMAKE:-cmake}

for tool in makensis cygpath "$cmake"; do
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
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS='-C target-feature=+crt-static'
(cd "$client" && "${CARGO:-cargo}" build --release --workspace)
(cd "$root/server-rust" && "${CARGO:-cargo}" build --release)
"$cmake" -S "$root/server-c" -B "$root/server-c/build" -DCMAKE_BUILD_TYPE=RelWithDebInfo
"$cmake" --build "$root/server-c/build"

# The demo servers with their A2L files, made from these very programs, and
# their client sessions.
demos=$dest/demos
rm -rf "$demos"
mkdir -p "$demos"
for pair in server-c:build/xcp_demo_c server-rust:target/release/xcp-demo-rust; do
    name=${pair%%:*}
    exe=$root/$name/${pair#*:}.exe
    bin=$(basename "$exe" .exe)
    cp "$exe" "$demos/$bin.exe"
    "$client/target/release/xcp-a2l" --quiet --elf "$(cygpath -w "$exe")" \
        --out "$(cygpath -w "$demos/$bin.a2l")"
    sed "s|^a2l *= *\"demo.a2l\"|a2l       = \"../a2l/$bin.a2l\"|" \
        "$root/$name/client.toml" > "$demos/$name.toml"
    grep -F "\"../a2l/$bin.a2l\"" "$demos/$name.toml" >/dev/null || {
        echo "$pkg: could not point $name/client.toml at $bin.a2l" >&2
        exit 1
    }
done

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
    "-DDEMO_DIR=$(cygpath -w "$demos")" \
    "-DROOT=$(cygpath -w "$root")" \
    "-DOUT=$(cygpath -w "$out")" \
    "$(cygpath -w "$root/packaging/win.nsi")"
echo "$out"
