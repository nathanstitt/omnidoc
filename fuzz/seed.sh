#!/usr/bin/env bash
# Fills fuzz/corpus/<target>/ from testdata/. Run from any directory.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/.." && pwd)"
corpus="$here/corpus"
cap=300
convert_cap=200

# `files <ext>...` prints the matching files, sorted, without the snapshot
# copies (they repeat the sources).
files() {
    local args=() ext
    for ext in "$@"; do
        args+=(-o -iname "*.$ext")
    done
    find "$root/testdata" -path "$root/testdata/snapshots" -prune -o -type f \
        \( -false "${args[@]}" \) -print | LC_ALL=C sort
}

# `fill <target> <ext>...` copies up to $cap files into the corpus of a target.
fill() {
    local target="$1" i=0 f
    shift
    mkdir -p "$corpus/$target"
    while IFS= read -r f; do
        i=$((i + 1))
        [ "$i" -gt "$cap" ] && break
        cp "$f" "$corpus/$target/$(printf '%04d' "$i")-$(basename "$f")"
    done < <(files "$@")
}

rm -rf "$corpus"
mkdir -p "$corpus"

fill open_docx docx
fill docx_reader docx
fill open_xlsx xlsx
fill xlsx_reader xlsx
fill xlsx_edit_save xlsx
fill open_xls xls
fill xls_reader xls
fill open_pdf pdf
fill open_html html htm xhtml xht
fill html_parse html htm xhtml xht
fill open_md md
fill open_txt txt
fill open_svg svg
fill open_png png
fill open_jpeg jpg jpeg
# `make_seeds` adds more WebP files below, from the WebP writer of omnidoc.
fill open_webp webp
# The `.hevc` files under testdata/gen/heif are raw HEVC streams, not HEIF
# containers, so only `.heic` files go here.
fill open_heic heic

(cd "$here" && cargo run --release --quiet --bin make_seeds -- "$root" "$corpus")

# convert_write: a sample of every format, sorted, one selector byte in front.
mkdir -p "$corpus/convert_write"
i=0
while IFS= read -r f; do
    [ "$i" -ge "$convert_cap" ] && break
    out="$corpus/convert_write/$(printf '%04d' "$i")"
    { printf "\\x$(printf '%02x' $((i % 15)))"; cat "$f"; } >"$out"
    i=$((i + 1))
done < <(
    for t in open_docx open_xlsx open_xls open_pdf open_html open_md open_txt open_svg \
        open_png open_jpeg open_webp open_heic open_rtf open_pptx open_epub open_csv open_tsv; do
        find "$corpus/$t" -type f | LC_ALL=C sort | head -n 12
    done
)

status=0
for dir in "$here"/fuzz_targets/*.rs; do
    target="$(basename "$dir" .rs)"
    if [ -z "$(ls -A "$corpus/$target" 2>/dev/null)" ]; then
        echo "seed.sh: empty corpus for target $target" >&2
        status=1
    fi
done
exit "$status"
