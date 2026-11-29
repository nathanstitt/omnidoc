// Package xls reads legacy Excel workbooks (.xls): the BIFF8 format of Excel
// 97–2003, and the BIFF5/BIFF7 format of Excel 5.0 and Excel 95, held in a
// Compound File Binary (OLE2) container.
//
// OpenBytes returns the same model as pkg/xlsx, so one code path reads .xls
// and .xlsx files: sheet names and visibility, the dense padded cell grid
// with each cell's display Text and typed Value, merged ranges, row heights,
// column widths, hidden rows and columns, frozen panes, gridline state, tab
// colours, the date system, and each cell's resolved Style (font, fill,
// borders, alignment, number format, protection).
//
// A cell's Text is its cached value rendered through its number format by
// the same formatter pkg/xlsx uses, so a number and a format code give the
// same Text from either file format. A formula cell carries its cached
// value; Cell.Formula stays "" because the reader does not decode formula
// tokens back to source text. Defined names, hyperlinks, cell notes,
// conditional formats, autofilters, charts, pictures, and VBA are not read.
package xls

import (
	"context"
	"errors"
	"fmt"
	"os"

	"github.com/nathanstitt/omnidoc/pkg/internal/cfb"
	"github.com/nathanstitt/omnidoc/pkg/xlsx"
)

var (
	// ErrNotXLS reports data that is not a compound file, or a compound file
	// with no Workbook or Book stream (a .doc, a .ppt, or an encrypted .xlsx).
	ErrNotXLS = errors.New("xls: not an xls workbook")
	// ErrEncrypted reports a workbook protected by a password to open (a
	// FILEPASS record). The reader does not decrypt.
	ErrEncrypted = errors.New("xls: workbook is encrypted")
	// ErrUnsupportedVersion reports a BIFF version that the reader does not
	// read: BIFF2, BIFF3, and BIFF4 (Excel 2.x–4.0).
	ErrUnsupportedVersion = errors.New("xls: unsupported BIFF version")
	// ErrCorrupt reports a workbook whose container or record stream is
	// broken: a truncated record, a sheet offset outside the stream, or a
	// broken compound file. The wrapping error names the defect.
	ErrCorrupt = errors.New("xls: corrupt workbook")
	// ErrTooLarge reports a sheet whose used range is larger than
	// MaxGridCells, so its dense grid would not fit in memory.
	ErrTooLarge = errors.New("xls: sheet too large")
)

// MaxGridCells caps the number of cells (rows × columns of the used range)
// in one sheet's dense grid. A full BIFF8 sheet is 65536 × 256 cells; a used
// range larger than this cap gives ErrTooLarge, so a small hostile file
// cannot make the reader allocate gigabytes.
const MaxGridCells = 1 << 23

// MaxFileSize caps the input size that Open reads.
const MaxFileSize = 256 << 20

// Open reads and parses the .xls file at pathName.
func Open(ctx context.Context, pathName string) (*xlsx.Workbook, error) {
	fi, err := os.Stat(pathName)
	if err != nil {
		return nil, fmt.Errorf("xls: %w", err)
	}
	if fi.Size() > MaxFileSize {
		return nil, fmt.Errorf("%w: %s is %d bytes (cap %d)", ErrTooLarge, pathName, fi.Size(), MaxFileSize)
	}
	data, err := os.ReadFile(pathName)
	if err != nil {
		return nil, fmt.Errorf("xls: %w", err)
	}
	return OpenBytes(ctx, data)
}

// OpenBytes parses a BIFF8 (or BIFF5/BIFF7) .xls workbook into the same model
// pkg/xlsx returns. It does not keep a reference to data after it returns.
func OpenBytes(ctx context.Context, data []byte) (*xlsx.Workbook, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	stream, err := workbookStream(data)
	if err != nil {
		return nil, err
	}
	return parseWorkbook(ctx, stream)
}

// IsXLS reports whether data is a compound file that holds a Workbook or
// Book stream: the test DetectFormat uses. It reads only the container.
func IsXLS(data []byte) bool {
	if !cfb.IsCFB(data) {
		return false
	}
	f, err := cfb.Open(data)
	if err != nil {
		return false
	}
	return f.HasStream("Workbook") || f.HasStream("Book")
}

// workbookStream opens the container and returns the BIFF record stream:
// "Workbook" (BIFF8, and BIFF7 from some writers) or "Book" (BIFF5).
func workbookStream(data []byte) ([]byte, error) {
	if !cfb.IsCFB(data) {
		return nil, ErrNotXLS
	}
	f, err := cfb.Open(data)
	if err != nil {
		if errors.Is(err, cfb.ErrNotCFB) {
			return nil, ErrNotXLS
		}
		return nil, fmt.Errorf("%w: %w", ErrCorrupt, err)
	}
	for _, name := range []string{"Workbook", "Book"} {
		if !f.HasStream(name) {
			continue
		}
		s, err := f.ReadStream(name)
		if err != nil {
			return nil, fmt.Errorf("%w: %w", ErrCorrupt, err)
		}
		return s, nil
	}
	if f.HasStream("EncryptedPackage") {
		return nil, fmt.Errorf("%w: compound file holds an encrypted OOXML package", ErrNotXLS)
	}
	return nil, fmt.Errorf("%w: compound file has no Workbook or Book stream", ErrNotXLS)
}
