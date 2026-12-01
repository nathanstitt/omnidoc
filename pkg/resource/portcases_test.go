package resource

// Differential cases for the Rust port (rust/crates/resource): LoadDataURL
// on a list of URLs, valid and not. It runs only when OMNIDOC_RECORD_DIR is
// set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/resource -run TestRecordDataURLs

import (
	"bufio"
	"encoding/binary"
	"os"
	"path/filepath"
	"testing"
)

func TestRecordDataURLs(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record data URL cases for the Rust port")
	}
	metas := []string{"", "text/plain", "image/png", "text/css;charset=utf-8", ";base64", "image/png;base64",
		"text/plain;charset=x;base64", "a;base64;b", ";BASE64", "image/svg+xml;utf8"}
	payloads := []string{"", "hello", "aGVsbG8=", "aGVsbG8", "aGVsbA==", "aGVsbA=", "aGVsbA", "aGVs", "aGV=bG8=", "aGVsbG8=x",
		"aGVsbA==x", "a", "ab==", "ab=", "abc=", "ab=c", "====", "aGVsbP==", "!!!!", "a b c", "%41%42", "%4", "%zz", "%", "a+b",
		"<svg fill='%23f00'/>", "<svg fill='#f00'/>", "x?y", "x?", "café", "%C3%A9", "/9j/4AAQ", "//8=", "__8=", "-_8="}
	var urls []string
	for _, m := range metas {
		for _, p := range payloads {
			urls = append(urls, "data:"+m+","+p)
		}
	}
	urls = append(urls,
		"", "data:", "data:text/plain", "DATA:,x", "Data:;base64,aGk=", "data:/x,y", "data://x,y", "http://x/,y", "x,y",
		":,x", "data:,a\nb", "data:,a\tb", "data:,a\x7fb", "data:,x#%zz", "data:,x#frag", "data:,%00", "1data:,x",
		"da-ta:,x", "data:,,,", "data:;base64,,", " data:,x", "data:,x ", "data:text/plain;base64,aGVsbG8gd29ybGQ=")

	out, err := os.Create(filepath.Join(dir, "dataurl-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	w := bufio.NewWriter(out)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	str := func(s string) {
		put(uint32(len(s)))
		_, _ = w.WriteString(s)
	}
	_, _ = w.WriteString("ODUV1\x00")
	put(uint32(len(urls)))
	ok := 0
	for _, u := range urls {
		str(u)
		data, mediatype, err := LoadDataURL(u)
		put(err == nil)
		if err == nil {
			ok++
		}
		str(string(data))
		str(mediatype)
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d URLs (%d decode)", len(urls), ok)
}
