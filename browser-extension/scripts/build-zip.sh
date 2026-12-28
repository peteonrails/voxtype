#!/usr/bin/env bash
# Zip the extension for upload to the Chrome Web Store.
#
#   scripts/build-zip.sh [--out DIR]
#
# Writes DIR/voxtype-meeting-speakers-<version>.zip (DIR defaults to
# browser-extension/dist). The store build differs from the unpacked
# extension in one way: the manifest's "key" is removed. The store refuses
# a manifest with a key and gives the item its own ID; the key only pins
# the ID of the unpacked copy (objooogogofibigdcmeonejabaiahmoo) that
# developers and the voxtype packages load.
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
SRC=$HERE/extension
OUT=$HERE/dist

while [[ $# -gt 0 ]]; do
    case $1 in
        --out) OUT=$2; shift 2 ;;
        -h|--help) sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done

command -v zip >/dev/null || { echo "needs zip" >&2; exit 1; }
command -v python3 >/dev/null || { echo "needs python3" >&2; exit 1; }

version=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' "$SRC/manifest.json")
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

# Only the files the extension ships: no dotfiles, editor droppings or tests.
(cd "$SRC" && find . -type f ! -name '.*' ! -name '*~' ! -name '*.swp' -print0 \
    | xargs -0 -I{} install -D -m 644 {} "$stage/{}")
python3 - "$stage/manifest.json" <<'PY'
import json, sys
path = sys.argv[1]
m = json.load(open(path))
m.pop("key", None)
json.dump(m, open(path, "w"), indent=2)
open(path, "a").write("\n")
PY

mkdir -p "$OUT"
zipfile=$OUT/voxtype-meeting-speakers-$version.zip
rm -f "$zipfile"
# Sorted names and fixed timestamps so the same tree gives the same zip.
(cd "$stage" && find . -exec touch -h -d '2000-01-01 00:00:00Z' {} + \
    && find . -type f | LC_ALL=C sort | TZ=UTC zip -X -q -@ "$zipfile")
echo "$zipfile"
