#!/usr/bin/env bash
# Render the extension icons from voxtype's own icon, assets/icon.svg.
#
# Chrome wants 16, 32, 48 and 128 px. The Web Store asks for the 128 px
# icon's artwork to fill 96 x 96 with 16 px of transparent padding, so that
# one is rendered at 96 and padded; the small ones use the whole canvas.
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
SVG=$HERE/../assets/icon.svg
OUT=$HERE/extension/icons

command -v rsvg-convert >/dev/null || { echo "needs rsvg-convert (librsvg)" >&2; exit 1; }
command -v magick >/dev/null || { echo "needs magick (ImageMagick 7)" >&2; exit 1; }

mkdir -p "$OUT"
for size in 16 32 48; do
    rsvg-convert -w "$size" -h "$size" "$SVG" -o "$OUT/icon-$size.png"
done
tmp=$(mktemp --suffix=.png)
trap 'rm -f "$tmp"' EXIT
rsvg-convert -w 96 -h 96 "$SVG" -o "$tmp"
magick "$tmp" -background none -gravity center -extent 128x128 -strip "$OUT/icon-128.png"
# -strip and a fixed date keep the PNGs byte-stable between runs.
for f in "$OUT"/icon-*.png; do
    magick "$f" -strip -define png:exclude-chunks=date,time "$f"
done
ls -l "$OUT"
