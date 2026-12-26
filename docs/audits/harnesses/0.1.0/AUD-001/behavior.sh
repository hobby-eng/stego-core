#!/usr/bin/env bash
set -euo pipefail
h=$(dirname "$0")
build=$1
out=$2
python3 -I -c 'import sys; sys.stdout.buffer.write(b"P5\n8 8\n255\n"+bytes([128])*64)' | cjpeg -grayscale > "$out/flat.jpg"
python3 -I -c 'import sys,random; sys.stdout.buffer.write(b"P5\n480 360\n255\n"+random.Random(150).randbytes(480*360))' | cjpeg -quality 92 -grayscale > "$out/single.jpg"
mapfile -t libs < <(find "$build" -name 'libstego_core-*.rlib')
test "${#libs[@]}" -eq 1
args=()
while read -r dir; do args+=(-L "dependency=$dir"); done < <(find "$build" -name 'lib*' -printf '%h\n' | sort -u)
rustc --edition 2024 -C panic=abort "${args[@]}" --extern "stego_core=${libs[0]}" "$h/behavior.rs" -o "$out/behavior"
sha256sum "$out/behavior"
for input in tests/data/three-scans.jpg "$out/single.jpg"; do
    sha256sum "$input"
    "$out/behavior" "$out/flat.jpg" "$input"
done
