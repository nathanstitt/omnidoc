package omnidoc

import (
	"fmt"
	"os"

	"github.com/nathanstitt/omnidoc/pkg/xls"
)

// OpenXLSFile reads and renders a legacy .xls workbook at path, applying any
// options (e.g. WithSheets to select worksheets, WithPageSize for
// pagination).
func OpenXLSFile(path string, opts ...OpenOption) (*Document, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, fmt.Errorf("omnidoc: open xls %q: %w", path, err)
	}
	return OpenXLSBytes(data, opts...)
}

// OpenXLSBytes renders an in-memory legacy .xls workbook (BIFF8, or
// BIFF5/BIFF7) and returns a Document ready to rasterize or convert. pkg/xls
// reads it into the same model as .xlsx, and it renders through the same
// path as OpenXLSXBytes: cached cell values, number-formatted dates, merged
// spans, bold/italic, solid fills, and alignment, every visible sheet by
// default or the sheets WithSheets names. Errors wrap xls.ErrNotXLS,
// xls.ErrEncrypted, xls.ErrUnsupportedVersion, xls.ErrCorrupt, and
// xls.ErrTooLarge.
func OpenXLSBytes(data []byte, opts ...OpenOption) (*Document, error) {
	cfg := defaultOpenConfig()
	for _, opt := range opts {
		opt(&cfg)
	}
	wb, err := xls.OpenBytes(cfg.ctx, data)
	if err != nil {
		return nil, fmt.Errorf("omnidoc: %w", err)
	}
	sheets, err := selectSheets(wb, cfg.sheets)
	if err != nil {
		return nil, err
	}
	doc, err := OpenHTMLBytes([]byte(workbookToHTML(sheets)), opts...)
	if err != nil {
		return nil, err
	}
	doc.format = FormatXLS
	return doc, nil
}
