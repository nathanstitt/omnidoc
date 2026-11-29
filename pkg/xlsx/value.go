package xlsx

import (
	"strconv"
	"strings"
	"time"

	"github.com/nathanstitt/omnidoc/pkg/internal/numfmt"
)

// displayValue renders a raw cell's cached value as its display string.
func displayValue(c rawCell, shared []string, styles styleTable, date1904 bool) string {
	switch c.typ {
	case "s": // shared string
		idx, err := strconv.Atoi(strings.TrimSpace(c.value))
		if err != nil || idx < 0 || idx >= len(shared) {
			return ""
		}
		return shared[idx]
	case "str", "inlineStr": // formula string cache / inline string
		return c.value
	case "b":
		if strings.TrimSpace(c.value) == "1" {
			return "TRUE"
		}
		return "FALSE"
	case "e": // error cell: the cached error text ("#DIV/0!")
		return c.value
	default: // numeric
		return formatNumber(strings.TrimSpace(c.value), styles.formatCode(styles.numFmtID(c.styleIdx)), date1904)
	}
}

// formatCode resolves a numFmtId to its format code: custom codes from the
// styles part, else the builtin table (only the ids the formatter consults).
func (st styleTable) formatCode(id int) string {
	if code, ok := st.customFmt[id]; ok {
		return code
	}
	if code, ok := numfmt.BuiltinDisplay(id); ok {
		return code
	}
	return "" // General
}

// resolveNumFmt resolves a numFmtId to its pattern for the structured path:
// custom codes win, then the complete builtin table; "" is General.
func resolveNumFmt(id int, custom map[int]string) string {
	if code, ok := custom[id]; ok {
		return code
	}
	code, _ := numfmt.Builtin(id)
	return code
}

// typedValue derives a cell's typed cached value — the structured companion
// to displayValue (which is unchanged and keeps producing Text).
func typedValue(c rawCell, shared []string, styles styleTable, date1904 bool) Value {
	switch c.typ {
	case "s":
		idx, err := strconv.Atoi(strings.TrimSpace(c.value))
		if err != nil || idx < 0 || idx >= len(shared) {
			return Value{Kind: KindString}
		}
		return Value{Kind: KindString, S: shared[idx]}
	case "str", "inlineStr":
		return Value{Kind: KindString, S: c.value}
	case "b":
		return Value{Kind: KindBool, B: strings.TrimSpace(c.value) == "1"}
	case "e":
		return Value{Kind: KindError, S: c.value}
	default: // numeric
		raw := strings.TrimSpace(c.value)
		if raw == "" {
			return Value{} // a style-only cell holds no value
		}
		f, err := strconv.ParseFloat(raw, 64)
		if err != nil {
			return Value{Kind: KindString, S: c.value} // malformed number: keep the text
		}
		code := resolveNumFmt(styles.numFmtID(c.styleIdx), styles.customFmt)
		if isDateCode(code) {
			return Value{Kind: KindDate, F: f, T: serialToTime(f, date1904)}
		}
		return Value{Kind: KindNumber, F: f}
	}
}

// serialToTime converts an Excel serial to a UTC time under the workbook's
// date system, rounding the fractional day to whole seconds.
func serialToTime(serial float64, date1904 bool) time.Time {
	return numfmt.SerialToTime(serial, date1904)
}

// formatNumber renders a numeric cached value through its format code (see
// numfmt.FormatRaw).
func formatNumber(raw, code string, date1904 bool) string {
	return numfmt.FormatRaw(raw, code, date1904)
}

// trimFloat is Excel's "General" (see numfmt.General).
func trimFloat(f float64) string { return numfmt.General(f) }

// isDateCode reports whether a format code renders a date or a time.
func isDateCode(code string) bool { return numfmt.IsDate(code) }

// date1904Offset is the distance between the date systems: 1904-01-01, day 0
// of the 1904 system, is serial 1462 in the 1900 system (which counts
// Excel's fictitious 1900-02-29).
const date1904Offset = 1462

// Serial1900 converts a serial from a workbook's date system to the 1900
// system: it adds 1462 days when date1904 is set and returns the serial
// unchanged otherwise. The time-of-day fraction is kept.
func Serial1900(serial float64, date1904 bool) float64 {
	if date1904 {
		return serial + date1904Offset
	}
	return serial
}

// SerialFrom1900 converts a 1900-system serial to a workbook's date system
// (the inverse of Serial1900).
func SerialFrom1900(serial float64, date1904 bool) float64 {
	if date1904 {
		return serial - date1904Offset
	}
	return serial
}
