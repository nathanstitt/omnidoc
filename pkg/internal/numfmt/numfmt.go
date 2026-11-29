// Package numfmt holds the spreadsheet number-format logic that the .xlsx
// and .xls readers share: the builtin format table, date-code detection,
// Excel serial to time conversion, and the display string a cached number
// gets through its format code. Both readers call it, so the same number and
// format code give the same Text whatever file format they came from.
package numfmt

import (
	"strconv"
	"strings"
	"time"
)

// Builtin returns the code of builtin number format id (ECMA-376 §18.8.30,
// the same ids BIFF8 uses), and false for an id with no fixed code. Id 0
// (General) returns "" and true.
func Builtin(id int) (string, bool) {
	if id == 0 {
		return "", true
	}
	code, ok := builtinNumFmtAll[id]
	return code, ok
}

// BuiltinDisplay returns the code of builtin format id from the subset the
// display formatter distinguishes (dates, times, percents). Other ids give
// false, so they display as General.
func BuiltinDisplay(id int) (string, bool) {
	code, ok := builtinNumFmt[id]
	return code, ok
}

// IsDate reports whether a format code renders a date or a time.
func IsDate(code string) bool { return isDateCode(code) }

// SerialToTime converts an Excel serial to a UTC time under the workbook's
// date system.
func SerialToTime(serial float64, date1904 bool) time.Time { return serialToTime(serial, date1904) }

// Epoch returns serial 0 of the workbook's date system.
func Epoch(date1904 bool) time.Time {
	if date1904 {
		return excelEpoch1904
	}
	return excelEpoch1900
}

// General renders f as Excel's General format does.
func General(f float64) string { return trimFloat(f) }

// FormatRaw renders a numeric cached value held as text (the .xlsx <v>
// form) through its format code. A value that does not parse as a number
// passes through unchanged.
func FormatRaw(raw, code string, date1904 bool) string { return formatNumber(raw, code, date1904) }

// Format renders a number through its format code: date and time codes
// convert the Excel serial, percent codes scale and add "%", and every other
// code renders as General.
func Format(f float64, code string, date1904 bool) string {
	switch {
	case isDateCode(code):
		return formatSerialDate(f, code, date1904)
	case strings.Contains(code, "%"):
		return trimFloat(f*100) + "%"
	default:
		return trimFloat(f)
	}
}

// builtinNumFmt is the subset of Excel's builtin number formats the formatter
// distinguishes: dates/times (14-22, 45-47) and percents (9, 10). Everything
// else renders as General.
var builtinNumFmt = map[int]string{
	9:  "0%",
	10: "0.00%",
	14: "mm-dd-yy",
	15: "d-mmm-yy",
	16: "d-mmm",
	17: "mmm-yy",
	18: "h:mm AM/PM",
	19: "h:mm:ss AM/PM",
	20: "h:mm",
	21: "h:mm:ss",
	22: "m/d/yy h:mm",
	45: "mm:ss",
	46: "[h]:mm:ss",
	47: "mmss.0",
}

// builtinNumFmtAll is the COMPLETE builtin id table (ECMA-376 §18.8.30, the
// implied formats every producer shares; 0 = General is the "" zero value).
// The display formatter deliberately keeps consulting only builtinNumFmt so
// rendered Text is unchanged; this table serves the structured path —
// Style.NumFmt resolution and date typing — and, later, code→id reuse in the
// editor.
var builtinNumFmtAll = map[int]string{
	1:  "0",
	2:  "0.00",
	3:  "#,##0",
	4:  "#,##0.00",
	9:  "0%",
	10: "0.00%",
	11: "0.00E+00",
	12: "# ?/?",
	13: "# ??/??",
	14: "mm-dd-yy",
	15: "d-mmm-yy",
	16: "d-mmm",
	17: "mmm-yy",
	18: "h:mm AM/PM",
	19: "h:mm:ss AM/PM",
	20: "h:mm",
	21: "h:mm:ss",
	22: "m/d/yy h:mm",
	37: "#,##0 ;(#,##0)",
	38: "#,##0 ;[Red](#,##0)",
	39: "#,##0.00;(#,##0.00)",
	40: "#,##0.00;[Red](#,##0.00)",
	45: "mm:ss",
	46: "[h]:mm:ss",
	47: "mmss.0",
	48: "##0.0E+0",
	49: "@",
}

// serialToTime converts an Excel serial to a UTC time under the workbook's
// date system, rounding the fractional day to whole seconds.
func serialToTime(serial float64, date1904 bool) time.Time {
	epoch := excelEpoch1900
	if date1904 {
		epoch = excelEpoch1904
	}
	days := int(serial)
	frac := serial - float64(days)
	secs := int(frac*86400 + 0.5)
	return epoch.AddDate(0, 0, days).Add(time.Duration(secs) * time.Second)
}

// formatNumber renders a numeric cached value through its format code:
// date/time codes convert the Excel serial, percent codes scale and suffix,
// and everything else — including custom codes the formatter does not model —
// renders as Excel "General" (a documented degrade; the value is never lost).
func formatNumber(raw, code string, date1904 bool) string {
	f, err := strconv.ParseFloat(raw, 64)
	if err != nil {
		return raw // a malformed number passes through verbatim
	}
	return Format(f, code, date1904)
}

// trimFloat is Excel's "General": the shortest representation that round-trips,
// with plain notation for the magnitudes tables actually hold.
func trimFloat(f float64) string {
	if f == float64(int64(f)) && f >= -1e15 && f <= 1e15 {
		return strconv.FormatInt(int64(f), 10)
	}
	return strconv.FormatFloat(f, 'g', -1, 64)
}

// isDateCode reports whether a format code renders a date or time: it contains
// a day/month/year/hour/second token outside of quoted literals, escapes, and
// brackets — except a bracketed ELAPSED token ([h], [mm], [ss]), which is a
// time code, unlike a color/condition bracket ([Magenta], [>=100]) whose
// letters must not match. ("General" and numeric codes contain none.)
func isDateCode(code string) bool {
	if code == "" {
		return false
	}
	inQuote := false
	for i := 0; i < len(code); i++ {
		ch := code[i]
		switch {
		case inQuote:
			if ch == '"' {
				inQuote = false
			}
		case ch == '"':
			inQuote = true
		case ch == '\\':
			i++ // skip the escaped literal
		case ch == '[':
			end := strings.IndexByte(code[i:], ']')
			if end < 0 {
				return false // malformed; treat as non-date
			}
			if isElapsedToken(code[i+1 : i+end]) {
				return true
			}
			i += end
		case ch == 'y' || ch == 'd' || ch == 'h' || ch == 's' || ch == 'm' || ch == 'Y' || ch == 'D' || ch == 'H' || ch == 'S' || ch == 'M':
			return true
		}
	}
	return false
}

// isElapsedToken reports whether a bracket's content is an elapsed-time token:
// one or more of the same h/m/s letter ("h", "mm", "ss").
func isElapsedToken(s string) bool {
	if s == "" {
		return false
	}
	c := s[0] | 0x20 // lowercase
	if c != 'h' && c != 'm' && c != 's' {
		return false
	}
	for i := 0; i < len(s); i++ {
		if s[i]|0x20 != c {
			return false
		}
	}
	return true
}

// excelEpoch1900 is the serial-0 moment of the 1900 date system. Excel calls
// 1900-01-01 serial 1 AND (for Lotus 1-2-3 compatibility) believes 1900 was a
// leap year; anchoring serial 0 at 1899-12-30 makes every serial from
// 1900-03-01 onward — i.e. all real-world data — convert correctly.
var excelEpoch1900 = time.Date(1899, 12, 30, 0, 0, 0, 0, time.UTC)

// excelEpoch1904 is the serial-0 moment of the 1904 date system (old Mac Excel).
var excelEpoch1904 = time.Date(1904, 1, 1, 0, 0, 0, 0, time.UTC)

// formatSerialDate converts an Excel serial to a readable date/time string:
// dates as 2006-01-02, date-times as 2006-01-02 15:04, pure times as 15:04:05.
func formatSerialDate(serial float64, code string, date1904 bool) string {
	t := serialToTime(serial, date1904)

	hasDate := containsAny(strings.ToLower(stripLiterals(code)), "y", "d")
	hasTime := containsAny(strings.ToLower(stripLiterals(code)), "h", "s")
	switch {
	case serial < 1 || (hasTime && !hasDate):
		return t.Format("15:04:05")
	case hasTime:
		return t.Format("2006-01-02 15:04")
	default:
		return t.Format("2006-01-02")
	}
}

// stripLiterals removes quoted literals and escaped characters from a format
// code so token checks do not match literal text.
func stripLiterals(code string) string {
	var sb strings.Builder
	inQuote := false
	for i := 0; i < len(code); i++ {
		ch := code[i]
		switch {
		case inQuote:
			if ch == '"' {
				inQuote = false
			}
		case ch == '"':
			inQuote = true
		case ch == '\\':
			i++
		default:
			sb.WriteByte(ch)
		}
	}
	return sb.String()
}

func containsAny(s string, subs ...string) bool {
	for _, sub := range subs {
		if strings.Contains(s, sub) {
			return true
		}
	}
	return false
}
