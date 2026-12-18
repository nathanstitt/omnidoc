#!/bin/sh
# Makes testdata/odf/sample.{odt,ods,odp} from the sources in this folder.
# With LibreOffice (soffice) it converts the sources; with no LibreOffice it
# zips the minimal packages of min/<type>/. Run from any folder.
set -e
here=$(cd "$(dirname "$0")" && pwd)
out=$(dirname "$here")
soffice=${SOFFICE:-/Applications/LibreOffice.app/Contents/MacOS/soffice}
[ -x "$soffice" ] || soffice=$(command -v soffice || true)

if [ -n "$soffice" ]; then
    work=$(mktemp -d)
    # An own profile keeps a running LibreOffice from blocking the conversion.
    prof="-env:UserInstallation=file://$work/profile"
    "$soffice" "$prof" --headless --convert-to odt --outdir "$work" "$here/sample.fodt"
    "$soffice" "$prof" --headless --convert-to ods --outdir "$work" "$here/sample.csv"
    "$soffice" "$prof" --headless --convert-to odp --outdir "$work" "$here/sample.fodp"
    cp "$work/sample.odt" "$work/sample.ods" "$work/sample.odp" "$out/"
    rm -rf "$work"
else
    for pair in text:odt spreadsheet:ods presentation:odp; do
        type=${pair%%:*}
        ext=${pair##*:}
        rm -f "$out/sample.$ext"
        (
            cd "$here/min/$type"
            # The mimetype entry is first and stored (ODF Part 2, 3.3).
            zip -X -0 "$out/sample.$ext" mimetype
            zip -X -r "$out/sample.$ext" META-INF content.xml styles.xml
        )
    done
fi
