package xls

import (
	"bytes"
	"context"
	"encoding/json"
	"flag"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/nathanstitt/omnidoc/pkg/xlsx"
)

var update = flag.Bool("update", false, "rewrite the golden files")

var samples = []string{"testdrive-customers", "testdrive-vendors"}

type goldenCell struct {
	Text string   `json:"text,omitempty"`
	Kind string   `json:"kind"`
	F    *float64 `json:"f,omitempty"`
	S    string   `json:"s,omitempty"`
	B    bool     `json:"b,omitempty"`
	T    string   `json:"t,omitempty"`
}

type goldenSheet struct {
	Name       string         `json:"name"`
	Visibility int            `json:"visibility"`
	Cells      [][]goldenCell `json:"cells"`
}

var kindNames = map[xlsx.Kind]string{
	xlsx.KindEmpty: "empty", xlsx.KindString: "string", xlsx.KindNumber: "number",
	xlsx.KindBool: "bool", xlsx.KindDate: "date", xlsx.KindError: "error",
}

func goldenOf(wb *xlsx.Workbook) []goldenSheet {
	var out []goldenSheet
	for _, s := range wb.Sheets {
		gs := goldenSheet{Name: s.Name, Visibility: int(s.Visibility)}
		for _, row := range s.Cells {
			var gr []goldenCell
			for _, c := range row {
				g := goldenCell{Text: c.Text, Kind: kindNames[c.Value.Kind], S: c.Value.S, B: c.Value.B}
				if c.Value.Kind == xlsx.KindNumber || c.Value.Kind == xlsx.KindDate {
					f := c.Value.F
					g.F = &f
				}
				if c.Value.Kind == xlsx.KindDate {
					g.T = c.Value.T.Format(time.RFC3339)
				}
				gr = append(gr, g)
			}
			gs.Cells = append(gs.Cells, gr)
		}
		out = append(out, gs)
	}
	return out
}

// TestSampleGoldens pins each cell's Text and Value for the two QuickBooks
// Online exports. Regenerate with -update and review the diff.
func TestSampleGoldens(t *testing.T) {
	for _, name := range samples {
		t.Run(name, func(t *testing.T) {
			wb, err := Open(context.Background(), filepath.Join("..", "..", "testdata", "xls", name+".xls"))
			if err != nil {
				t.Fatal(err)
			}
			got, err := json.MarshalIndent(goldenOf(wb), "", " ")
			if err != nil {
				t.Fatal(err)
			}
			got = append(got, '\n')
			path := filepath.Join("..", "..", "testdata", "xls", name+".golden.json")
			if *update {
				if err := os.WriteFile(path, got, 0o644); err != nil {
					t.Fatal(err)
				}
				return
			}
			want, err := os.ReadFile(path)
			if err != nil {
				t.Fatalf("%v (run with -update to create it)", err)
			}
			if !bytes.Equal(got, want) {
				t.Errorf("%s differs from the golden file; run with -update and review the diff", name)
			}
		})
	}
}

// TestSampleAcceptance is the consumer's acceptance check: one visible sheet
// whose header row and data rows are what Excel shows, numbers as
// KindNumber, and blank cells as KindEmpty.
func TestSampleAcceptance(t *testing.T) {
	cases := []struct {
		name     string
		rows     int
		header   []string
		firstRow []string
		balance  float64
	}{
		{
			name:     "testdrive-customers",
			rows:     30,
			header:   []string{"Name", "Company name", "Street Address", "City", "State", "Country", "Zip", "Phone", "Email", "Customer type", "Attachments", "Open Balance"},
			firstRow: []string{"Amy's Bird Sanctuary", "Amy's Bird Sanctuary", "4581 Finch St.", "Bayshore", "CA", "", "94326", "(650) 555-3311", "Birds@Intuit.com", "", "", "239"},
			balance:  239,
		},
		{
			name:     "testdrive-vendors",
			rows:     27,
			header:   []string{"Vendor", "Company name", "Street Address", "City", "State", "Country", "Zip", "Phone", "Email", "1099 Tracking", "Attachments", "Open Balance"},
			firstRow: []string{"Bob's Burger Joint", "", "", "", "", "", "", "", "", "", "", "0"},
			balance:  0,
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			wb, err := Open(context.Background(), filepath.Join("..", "..", "testdata", "xls", tc.name+".xls"))
			if err != nil {
				t.Fatal(err)
			}
			if len(wb.Sheets) != 1 || wb.Sheets[0].Visibility != xlsx.SheetVisible {
				t.Fatalf("sheets = %d, want one visible sheet", len(wb.Sheets))
			}
			cells := wb.Sheets[0].Cells
			if len(cells) != tc.rows {
				t.Errorf("rows = %d, want %d", len(cells), tc.rows)
			}
			for i, want := range tc.header {
				if c := cells[0][i]; c.Text != want || c.Value.Kind != xlsx.KindString || !c.Style.Font.Bold {
					t.Errorf("header %d = %q (kind %d, bold %v), want bold %q", i, c.Text, c.Value.Kind, c.Style.Font.Bold, want)
				}
			}
			for i, want := range tc.firstRow {
				c := cells[1][i]
				if c.Text != want {
					t.Errorf("row 1 col %d = %q, want %q", i, c.Text, want)
				}
				if want == "" && c.Value.Kind != xlsx.KindEmpty {
					t.Errorf("row 1 col %d kind = %d, want KindEmpty", i, c.Value.Kind)
				}
			}
			last := cells[1][len(tc.header)-1]
			if last.Value.Kind != xlsx.KindNumber || last.Value.F != tc.balance || last.Style.NumFmt != "#,##0.00" {
				t.Errorf("balance = %+v fmt %q, want number %v with #,##0.00", last.Value, last.Style.NumFmt, tc.balance)
			}
		})
	}
}
