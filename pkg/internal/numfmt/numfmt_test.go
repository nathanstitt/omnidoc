package numfmt

import (
	"testing"
	"time"
)

func TestFormat(t *testing.T) {
	cases := []struct {
		f    float64
		code string
		want string
	}{
		{1234.5, "", "1234.5"},
		{3, "General", "3"},
		{0.125, "0.00%", "12.5%"},
		{45000, "mm-dd-yy", "2023-03-15"},
		{45000.5, "m/d/yy h:mm", "2023-03-15 12:00"},
		{0.75, "h:mm:ss", "18:00:00"},
		// Codes the formatter does not model render as General.
		{1234.5, "#,##0.00", "1234.5"},
		{1e20, "", "1e+20"},
	}
	for _, c := range cases {
		if got := Format(c.f, c.code, false); got != c.want {
			t.Errorf("Format(%v, %q) = %q, want %q", c.f, c.code, got, c.want)
		}
	}
	if got := FormatRaw("abc", "", false); got != "abc" {
		t.Errorf("FormatRaw passes a non-number through: got %q", got)
	}
}

func TestBuiltin(t *testing.T) {
	if code, ok := Builtin(0); !ok || code != "" {
		t.Errorf("Builtin(0) = %q, %v", code, ok)
	}
	if code, ok := Builtin(4); !ok || code != "#,##0.00" {
		t.Errorf("Builtin(4) = %q, %v", code, ok)
	}
	if _, ok := Builtin(5); ok {
		t.Error("Builtin(5) (locale currency) has a fixed code")
	}
	if _, ok := BuiltinDisplay(4); ok {
		t.Error("BuiltinDisplay(4) is in the display subset")
	}
	if code, ok := BuiltinDisplay(14); !ok || !IsDate(code) {
		t.Errorf("BuiltinDisplay(14) = %q, %v", code, ok)
	}
}

func TestSerialToTime(t *testing.T) {
	if got := SerialToTime(1, true); !got.Equal(time.Date(1904, 1, 2, 0, 0, 0, 0, time.UTC)) {
		t.Errorf("1904 serial 1 = %v", got)
	}
	if got := Epoch(false); !got.Equal(time.Date(1899, 12, 30, 0, 0, 0, 0, time.UTC)) {
		t.Errorf("1900 epoch = %v", got)
	}
}
