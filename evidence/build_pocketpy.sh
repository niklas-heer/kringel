#!/bin/sh
# Build PocketPy 2.2.1, the engine that measure.py compares Kringel with.
#
# Usage: evidence/build_pocketpy.sh OUTPUT
#
# Writes OUTPUT and OUTPUT.build. The second file records the flags and the
# SHA-256 of the sources and of the program. measure.py checks it, so that an
# older or different build cannot take part in a decision.
#
# Needs a C compiler. Kringel itself does not. -DNDEBUG turns off the internal
# checks of PocketPy (C assertions), as in the release build of Kringel.
set -eu

if [ $# -ne 1 ]; then
    echo "usage: $0 OUTPUT" >&2
    exit 2
fi
output=$1
release=https://github.com/pocketpy/pocketpy/releases/download/v2.2.1
host_program=$(dirname "$0")/embedders/pocketpy.c
flags="-O2 -DNDEBUG -std=c11"

folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT
for file in pocketpy.c pocketpy.h; do
    curl --fail --silent --show-error --location --output "$folder/$file" "$release/$file"
done

# Compile nothing unless both files are the expected ones.
(cd "$folder" && shasum -a 256 -c - >&2) <<SUMS
195e4401002afd4ff15d8ece0632bfc6695079e9813baf26f4842b7b8ac3bdd2  pocketpy.c
4a761b5891bcdb88a4caba735e05a830ea7db1579e5facd398c155796a0e80a4  pocketpy.h
SUMS

# macOS writes the file name into the program. Building under a fixed name keeps
# the SHA-256 the same for every OUTPUT.
program=$folder/pocketpy
# $flags is meant to become several arguments.
# shellcheck disable=SC2086
cc $flags -I "$folder" "$host_program" "$folder/pocketpy.c" -o "$program"
strip "$program"

sha256() {
    shasum -a 256 "$1" | cut -d ' ' -f 1
}
cat > "$program.build" <<RECORD
flags: $flags
pocketpy.c: $(sha256 "$folder/pocketpy.c")
pocketpy.h: $(sha256 "$folder/pocketpy.h")
host program: $(sha256 "$host_program")
program: $(sha256 "$program")
RECORD

mkdir -p "$(dirname "$output")"
mv "$program" "$output"
mv "$program.build" "$output.build"
echo "$output: $(wc -c < "$output" | tr -d ' ') bytes"
