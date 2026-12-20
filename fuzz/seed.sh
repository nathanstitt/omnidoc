#!/usr/bin/env bash
# Fills fuzz/corpus/<target>/ from testdata/. Run from any directory.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/.." && pwd)"
corpus="$here/corpus"
cap=300
convert_cap=200
# No seed is over 64 KiB (see "Seed size cap" in README.md). make_seeds.rs has
# the same value (MAX_SEED_BYTES) and writes reduced copies of the large XLSX
# files.
max_bytes=65536

size() {
    wc -c <"$1" | tr -d ' '
}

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
# A file over $max_bytes is skipped, with a line on stderr.
fill() {
    local target="$1" i=0 f bytes
    shift
    mkdir -p "$corpus/$target"
    while IFS= read -r f; do
        bytes="$(size "$f")"
        if [ "$bytes" -gt "$max_bytes" ]; then
            echo "seed.sh: $target: skip ${f#"$root"/}, $bytes bytes, over the seed cap" >&2
            continue
        fi
        i=$((i + 1))
        [ "$i" -gt "$cap" ] && break
        cp "$f" "$corpus/$target/$(printf '%04d' "$i")-$(basename "$f")"
    done < <(files "$@")
}

rm -rf "$corpus"
mkdir -p "$corpus"

fill open_docx docx
fill docx_reader docx
fill docx_editor docx
# docx_editor reads a selector byte first (even: the editor's own model, odd:
# the model of Document::open_bytes), so each package goes in twice.
for f in "$corpus/docx_editor"/*; do
    if [ "$(size "$f")" -lt "$max_bytes" ]; then
        for b in 00 01; do
            { printf '%b' "\\x$b"; cat "$f"; } >"$f-$b"
        done
    fi
    rm "$f"
done
fill open_xlsx xlsx
fill xlsx_reader xlsx
fill xlsx_edit_save xlsx
fill xlsx_apply_workbook xlsx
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
# The byte selects the writer (b % 15) and, for input with no magic bytes, the
# text reader (b / 15 % 4: Markdown, Text, CSV, TSV, as TEXT_READERS in
# src/lib.rs).
mkdir -p "$corpus/convert_write"
# A command substitution, not a process substitution: with its own `set -e`
# (bash does not pass errexit into it) a failure of the listing stops the
# script, where a process substitution failed with no sign and left the loop a
# shorter list.
convert_sources="$(
    set -e
    for t in open_docx open_xlsx open_xls open_pdf open_html open_md open_txt open_svg \
        open_png open_jpeg open_webp open_heic open_rtf open_pptx open_epub open_csv open_tsv; do
        # sed reads all of its input. `head` closed the pipe early, and the
        # SIGPIPE of sort then ended the listing (pipefail, errexit), so a run
        # lost the seeds of the later targets.
        find "$corpus/$t" -type f | LC_ALL=C sort | sed -n '1,12p'
    done
)"
i=0
# The seeds of each text reader (Markdown, Text, CSV, TSV).
reader_seeds=(0 0 0 0)
while IFS= read -r f; do
    [ "$i" -ge "$convert_cap" ] && break
    # The selector byte must not take the seed over the cap.
    [ "$(size "$f")" -ge "$max_bytes" ] && continue
    case "$(basename "$(dirname "$f")")" in
        open_txt) reader=1 ;;
        open_csv) reader=2 ;;
        open_tsv) reader=3 ;;
        *) reader=0 ;;
    esac
    out="$corpus/convert_write/$(printf '%04d' "$i")"
    { printf '%b' "\\x$(printf '%02x' $((i % 15 + 15 * reader)))"; cat "$f"; } >"$out"
    i=$((i + 1))
    reader_seeds[reader]=$((reader_seeds[reader] + 1))
done <<<"$convert_sources"
# Each text reader must have seeds: a short list fails here, not in silence.
for reader in 0 1 2 3; do
    if [ "${reader_seeds[reader]}" -eq 0 ]; then
        echo "seed.sh: convert_write has no seed for text reader $reader" >&2
        exit 1
    fi
done

status=0
for dir in "$here"/fuzz_targets/*.rs; do
    target="$(basename "$dir" .rs)"
    if [ -z "$(ls -A "$corpus/$target" 2>/dev/null)" ]; then
        echo "seed.sh: empty corpus for target $target" >&2
        status=1
    fi
done
while IFS= read -r f; do
    echo "seed.sh: ${f#"$corpus"/} is over the seed cap of $max_bytes bytes" >&2
    status=1
done < <(find "$corpus" -type f -size +"$max_bytes"c | LC_ALL=C sort)
exit "$status"
